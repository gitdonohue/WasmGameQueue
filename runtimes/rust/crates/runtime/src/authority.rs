//! Server-side authority: issues HMAC-signed session anchors, validates uploaded offline
//! segments against them and signs the verdict (`docs/architecture.md` §5.5 and §5.6).

use crate::artifacts::ArtifactStore;
use crate::sandbox::GameComponentSandboxFactory;
use crate::sequencer::{QueueSequencer, SequencerState};
use wasm_game_queue_protocol::{
    CommandEnvelope, HmacKeyRing, OutcomeStatus, QueueCommandPayload, ResponseEnvelope,
    SegmentUpload, SessionAnchor, Sha256Digest, SnapshotEnvelope, ValidationReceipt,
    ValidationVerdict, signed_record_digest,
};

/// Bounds the logical clock of an uploaded segment by real elapsed time, so offline play
/// cannot run faster than the wall clock allows (speed hacks, time travel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockEnvelope {
    /// Logical ticks per real second of the game (TermFarm: 1).
    pub ticks_per_second: u64,
    /// Extra ticks tolerated beyond the elapsed wall time (client clock skew).
    pub skew_tolerance_ticks: u64,
}

#[derive(Clone, Debug)]
pub struct ValidationPolicy {
    /// Lifetime of anchors issued by this authority (`None`: no expiry).
    pub anchor_ttl_ms: Option<u64>,
    pub clock: Option<ClockEnvelope>,
    /// Largest number of commands accepted in one segment.
    pub max_commands_per_segment: usize,
}

impl Default for ValidationPolicy {
    fn default() -> Self {
        Self {
            anchor_ttl_ms: Some(30 * 24 * 60 * 60 * 1000),
            clock: None,
            max_commands_per_segment: 1_000_000,
        }
    }
}

/// Result of [`ValidationAuthority::validate_segment`].
#[derive(Debug)]
pub struct SegmentValidation {
    /// Signed `ValidationReceipt` record, returned to the client either way.
    pub receipt_record: Vec<u8>,
    pub receipt: ValidationReceipt,
    /// Signed anchor for the next segment (accepted only).
    pub next_anchor_record: Option<Vec<u8>>,
    pub next_anchor: Option<SessionAnchor>,
    /// Checkpoint the next anchor points at; the server stores it by `snapshot_digest`.
    pub next_snapshot: Option<SnapshotEnvelope>,
    /// Server responses for the replayed commands.
    pub responses: Vec<ResponseEnvelope>,
}

impl SegmentValidation {
    pub fn is_accepted(&self) -> bool {
        self.receipt.is_accepted()
    }
}

struct Rejection {
    code: &'static str,
    message: String,
}

fn reject(code: &'static str, message: impl Into<String>) -> Rejection {
    Rejection {
        code,
        message: message.into(),
    }
}

/// Validation server authority holding the HMAC key ring. Stateless apart from the keys: the
/// caller stores checkpoints (`next_snapshot`) and passes the one an anchor names back in.
pub struct ValidationAuthority {
    keys: HmacKeyRing,
    policy: ValidationPolicy,
}

impl ValidationAuthority {
    pub fn new(keys: HmacKeyRing, policy: ValidationPolicy) -> Self {
        Self { keys, policy }
    }

    pub fn keys(&self) -> &HmacKeyRing {
        &self.keys
    }

    pub fn policy(&self) -> &ValidationPolicy {
        &self.policy
    }

    fn expiry(&self, now_unix_ms: u64) -> Option<u64> {
        self.policy
            .anchor_ttl_ms
            .map(|ttl| now_unix_ms.saturating_add(ttl))
    }

    /// Signs the anchor a brand-new session starts from. `principal` is the authenticated
    /// player every domain command must name as its actor (`None`: not checked).
    pub fn issue_genesis_anchor(
        &self,
        session_id: &str,
        principal: Option<&str>,
        now_unix_ms: u64,
    ) -> (Vec<u8>, SessionAnchor) {
        let mut anchor =
            SessionAnchor::genesis(session_id, principal.map(str::to_string), now_unix_ms);
        anchor.expires_at_unix_ms = self.expiry(now_unix_ms);
        (self.keys.sign_anchor(&anchor), anchor)
    }

    /// Replays `upload` on `sequencer` (a fresh, `Unbound` sequencer over the server's trusted
    /// artifact store, created with the same `QueueSequencerOptions` as the client) and signs the
    /// verdict. For a non-genesis anchor, pass the checkpoint it names as `anchor_snapshot`.
    pub fn validate_segment<S: ArtifactStore, F: GameComponentSandboxFactory>(
        &self,
        mut sequencer: QueueSequencer<S, F>,
        upload: &SegmentUpload,
        anchor_snapshot: Option<&SnapshotEnvelope>,
        now_unix_ms: u64,
    ) -> SegmentValidation {
        let anchor_digest = signed_record_digest(&upload.anchor_record);
        let first_sequence = upload.commands.first().map_or(0, |c| c.sequence);
        let mut responses = Vec::new();

        let anchor = match self.keys.verify_anchor(&upload.anchor_record) {
            Ok(a) => a,
            Err(e) => {
                let r = reject("InvalidAnchorSignature", e.to_string());
                return self.rejected(
                    String::new(),
                    anchor_digest,
                    first_sequence,
                    0,
                    Sha256Digest::ZERO,
                    r,
                    responses,
                    now_unix_ms,
                );
            }
        };

        let outcome = self.replay(
            &mut sequencer,
            &anchor,
            upload,
            anchor_snapshot,
            now_unix_ms,
            &mut responses,
        );
        let final_tick = sequencer.current_tick().max(anchor.anchor_tick);
        let final_transcript = if sequencer.state() == SequencerState::Unbound {
            anchor.transcript_digest
        } else {
            sequencer.rolling_transcript_digest()
        };
        let first_sequence = upload
            .commands
            .first()
            .map_or(anchor.next_sequence, |c| c.sequence);

        let snapshot = match outcome {
            Ok(snapshot) => snapshot,
            Err(r) => {
                return self.rejected(
                    anchor.session_id,
                    anchor_digest,
                    first_sequence,
                    final_tick,
                    final_transcript,
                    r,
                    responses,
                    now_unix_ms,
                );
            }
        };

        let final_state = snapshot.guest_snapshot.state_digest;
        let next_anchor = SessionAnchor {
            session_id: anchor.session_id.clone(),
            next_sequence: snapshot.sequence,
            anchor_tick: snapshot.logical_tick,
            state_digest: Some(final_state),
            transcript_digest: snapshot.rolling_transcript_digest,
            snapshot_digest: Some(snapshot.snapshot_digest),
            principal: anchor.principal.clone(),
            issued_at_unix_ms: now_unix_ms,
            expires_at_unix_ms: self.expiry(now_unix_ms),
        };
        let next_anchor_record = self.keys.sign_anchor(&next_anchor);
        let receipt = ValidationReceipt {
            session_id: anchor.session_id,
            anchor_digest,
            first_sequence,
            end_sequence: snapshot.sequence,
            final_tick: snapshot.logical_tick,
            verdict: ValidationVerdict::Accepted,
            rejection_code: String::new(),
            rejection_message: String::new(),
            final_state_digest: Some(final_state),
            final_transcript_digest: snapshot.rolling_transcript_digest,
            next_anchor_digest: Some(signed_record_digest(&next_anchor_record)),
            issued_at_unix_ms: now_unix_ms,
        };
        SegmentValidation {
            receipt_record: self.keys.sign_receipt(&receipt),
            receipt,
            next_anchor_record: Some(next_anchor_record),
            next_anchor: Some(next_anchor),
            next_snapshot: Some(snapshot),
            responses,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rejected(
        &self,
        session_id: String,
        anchor_digest: Sha256Digest,
        first_sequence: u64,
        final_tick: u64,
        final_transcript: Sha256Digest,
        rejection: Rejection,
        responses: Vec<ResponseEnvelope>,
        now_unix_ms: u64,
    ) -> SegmentValidation {
        let receipt = ValidationReceipt {
            session_id,
            anchor_digest,
            first_sequence,
            end_sequence: first_sequence,
            final_tick,
            verdict: ValidationVerdict::Rejected,
            rejection_code: rejection.code.to_string(),
            rejection_message: rejection.message,
            final_state_digest: None,
            final_transcript_digest: final_transcript,
            next_anchor_digest: None,
            issued_at_unix_ms: now_unix_ms,
        };
        SegmentValidation {
            receipt_record: self.keys.sign_receipt(&receipt),
            receipt,
            next_anchor_record: None,
            next_anchor: None,
            next_snapshot: None,
            responses,
        }
    }

    fn replay<S: ArtifactStore, F: GameComponentSandboxFactory>(
        &self,
        sequencer: &mut QueueSequencer<S, F>,
        anchor: &SessionAnchor,
        upload: &SegmentUpload,
        anchor_snapshot: Option<&SnapshotEnvelope>,
        now_unix_ms: u64,
        responses: &mut Vec<ResponseEnvelope>,
    ) -> Result<SnapshotEnvelope, Rejection> {
        if let Some(expires) = anchor.expires_at_unix_ms {
            if now_unix_ms > expires {
                return Err(reject(
                    "AnchorExpired",
                    format!("Anchor expired at {expires} ms."),
                ));
            }
        }
        if sequencer.state() != SequencerState::Unbound {
            return Err(reject(
                "ServerMisconfigured",
                "validate_segment needs a fresh sequencer.",
            ));
        }
        self.check_policy(anchor, &upload.commands, now_unix_ms)?;

        match (anchor.snapshot_digest, anchor_snapshot) {
            (None, _) => match upload.commands.first().map(|c| &c.command) {
                Some(QueueCommandPayload::InitSession { session_id, .. })
                    if *session_id == anchor.session_id => {}
                _ => {
                    return Err(reject(
                        "GenesisMustInitSession",
                        format!(
                            "A genesis segment must start with InitSession(\"{}\").",
                            anchor.session_id
                        ),
                    ));
                }
            },
            (Some(expected), Some(snapshot)) => {
                let matches = snapshot.snapshot_digest == expected
                    && snapshot.session_id == anchor.session_id
                    && snapshot.sequence == anchor.next_sequence
                    && snapshot.logical_tick == anchor.anchor_tick
                    && snapshot.rolling_transcript_digest == anchor.transcript_digest
                    && Some(snapshot.guest_snapshot.state_digest) == anchor.state_digest;
                if !matches {
                    return Err(reject(
                        "AnchorSnapshotMismatch",
                        "The checkpoint does not match the anchor.",
                    ));
                }
                sequencer.resume_from_snapshot(snapshot).map_err(|f| {
                    reject("AnchorRestoreFailed", format!("{}: {}", f.code, f.message))
                })?;
            }
            (Some(expected), None) => {
                return Err(reject(
                    "AnchorSnapshotMissing",
                    format!("Checkpoint {expected} is not available."),
                ));
            }
        }

        for cmd in &upload.commands {
            let response = sequencer.process_command(cmd);
            let failed = matches!(
                response.status,
                OutcomeStatus::LifecycleFault | OutcomeStatus::TrapFault
            );
            responses.push(response);
            if failed || sequencer.state() == SequencerState::Faulted {
                return Err(reject(
                    "ReplayFault",
                    format!("Command #{} faulted during server replay.", cmd.sequence),
                ));
            }
        }

        if sequencer.session_id() != Some(anchor.session_id.as_str()) {
            return Err(reject(
                "SessionMismatch",
                "The segment did not continue the anchored session.",
            ));
        }
        if sequencer.state() != SequencerState::Active {
            return Err(reject(
                "SegmentIncomplete",
                "The segment did not reach an Active session.",
            ));
        }

        let snapshot = sequencer
            .capture_snapshot()
            .map_err(|f| reject("CheckpointFailed", format!("{}: {}", f.code, f.message)))?;
        if snapshot.rolling_transcript_digest != upload.claimed_transcript_digest {
            return Err(reject(
                "TranscriptMismatch",
                format!(
                    "Client transcript {} != server transcript {}.",
                    upload.claimed_transcript_digest, snapshot.rolling_transcript_digest
                ),
            ));
        }
        if snapshot.guest_snapshot.state_digest != upload.claimed_state_digest {
            return Err(reject(
                "StateMismatch",
                format!(
                    "Client state {} != server state {}.",
                    upload.claimed_state_digest, snapshot.guest_snapshot.state_digest
                ),
            ));
        }
        Ok(snapshot)
    }

    fn check_policy(
        &self,
        anchor: &SessionAnchor,
        commands: &[CommandEnvelope],
        now_unix_ms: u64,
    ) -> Result<(), Rejection> {
        if commands.len() > self.policy.max_commands_per_segment {
            return Err(reject(
                "SegmentTooLarge",
                format!(
                    "{} commands exceed the limit of {}.",
                    commands.len(),
                    self.policy.max_commands_per_segment
                ),
            ));
        }
        let max_tick = self.policy.clock.map(|clock| {
            let elapsed_ms = now_unix_ms.saturating_sub(anchor.issued_at_unix_ms);
            let elapsed_ticks = (elapsed_ms as u128 * clock.ticks_per_second as u128 / 1000).min(u64::MAX as u128) as u64;
            anchor
                .anchor_tick
                .saturating_add(elapsed_ticks)
                .saturating_add(clock.skew_tolerance_ticks)
        });

        for (i, cmd) in commands.iter().enumerate() {
            let expected_sequence = anchor.next_sequence + i as u64;
            if cmd.sequence != expected_sequence {
                return Err(reject(
                    "SequenceGap",
                    format!(
                        "Expected command #{expected_sequence}, found #{}.",
                        cmd.sequence
                    ),
                ));
            }
            if cmd.logical_tick < anchor.anchor_tick {
                return Err(reject(
                    "ClockBeforeAnchor",
                    format!(
                        "Command #{} at tick {} precedes the anchor tick {}.",
                        cmd.sequence, cmd.logical_tick, anchor.anchor_tick
                    ),
                ));
            }
            if let Some(max_tick) = max_tick {
                if cmd.logical_tick > max_tick {
                    return Err(reject(
                        "ClockAheadOfWallTime",
                        format!(
                            "Command #{} at tick {} is past the allowed tick {max_tick}.",
                            cmd.sequence, cmd.logical_tick
                        ),
                    ));
                }
            }
            match &cmd.command {
                QueueCommandPayload::InitSession { .. } if !(anchor.is_genesis() && i == 0) => {
                    return Err(reject(
                        "ForbiddenCommand",
                        format!("Command #{} re-initializes the session.", cmd.sequence),
                    ));
                }
                QueueCommandPayload::RestoreSnapshot { .. } => {
                    return Err(reject(
                        "ForbiddenCommand",
                        format!("Command #{} restores a client snapshot.", cmd.sequence),
                    ));
                }
                QueueCommandPayload::DomainCommand { actor_id, .. } => {
                    if let Some(principal) = &anchor.principal {
                        if actor_id.as_deref() != Some(principal.as_str()) {
                            return Err(reject(
                                "ActorMismatch",
                                format!(
                                    "Command #{} acts as {actor_id:?}, not the session principal.",
                                    cmd.sequence
                                ),
                            ));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
