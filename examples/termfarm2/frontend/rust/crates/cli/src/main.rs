use std::io;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event};
use termfarm2_cli::{ui, App, CliOptions};
use termfarm2_client::{SessionController, TermFarm2Catalog};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if CliOptions::is_help_requested(&args) {
        println!("{}", CliOptions::USAGE);
        return ExitCode::SUCCESS;
    }

    let options = CliOptions::parse(&args);
    let artifacts_dir = options
        .artifacts_dir
        .clone()
        .unwrap_or_else(TermFarm2Catalog::default_artifacts_dir);
    let catalog = match TermFarm2Catalog::load(&artifacts_dir) {
        Ok(catalog) => catalog,
        Err(err) => {
            eprintln!("{err}");
            eprintln!(
                "Build the C# game logic artifacts first: pwsh -NoProfile -File examples/termfarm2/gamelogic/build.ps1"
            );
            return ExitCode::FAILURE;
        }
    };

    eprintln!("Loading C# WASM game component...");
    let mut app = App::new(SessionController::new(catalog), options);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &mut app);
    ratatui::restore();
    app.save_archive_quietly();

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("terminal error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> io::Result<()> {
    const TICK: Duration = Duration::from_secs(1);
    let mut next_tick = Instant::now() + TICK;

    while !app.should_quit {
        terminal.draw(|frame| ui::draw(frame, app))?;

        let timeout = next_tick.saturating_duration_since(Instant::now());
        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
            }
        }

        if Instant::now() >= next_tick {
            app.on_live_tick();
            next_tick += TICK;
        }
    }
    Ok(())
}
