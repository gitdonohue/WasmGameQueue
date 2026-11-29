use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use termfarm2_cli::{ui, App, CliOptions, Tab};
use termfarm2_client::{SessionController, TermFarm2Catalog};

fn test_app() -> App {
    let catalog = TermFarm2Catalog::load_default().expect("termfarm2 artifacts (run gamelogic/build.ps1)");
    let options = CliOptions::parse(&["--no-save".to_string(), "--paused".to_string()]);
    App::new(SessionController::new(catalog), options)
}

fn press(app: &mut App, c: char) {
    app.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
}

fn render(app: &App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(140, 40)).unwrap();
    terminal.draw(|f| ui::draw(f, app)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn options_parse_flags() {
    let args: Vec<String> = ["--new", "--seed", "42", "--save", "x.wgqi", "--paused"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let o = CliOptions::parse(&args);
    assert!(o.start_fresh && !o.enable_live_clock);
    assert_eq!(o.initial_seed, 42);
    assert_eq!(o.save_file_path.unwrap().to_str(), Some("x.wgqi"));
    assert!(CliOptions::parse(&["--no-save".to_string()]).save_file_path.is_none());
    assert!(CliOptions::is_help_requested(&["--help".to_string()]));
}

#[test]
fn farm_tab_renders_hud_plots_and_expand_card() {
    let app = test_app();
    let screen = render(&app);
    assert!(screen.contains("termfarm2"), "{screen}");
    assert!(screen.contains("150c"), "{screen}");
    assert!(screen.contains("Plot #3"), "{screen}");
    assert!(screen.contains("Buy Plot #4"), "{screen}");
    assert!(screen.contains("Empty Soil"), "{screen}");
}

#[test]
fn buy_plant_warp_harvest_sell_flow_via_keys() {
    let mut app = test_app();

    press(&mut app, '1');
    assert_eq!(app.session.current_farm.total_seeds, 1);
    let seed = app.selected_seed_id.clone().expect("selected seed after buy");

    press(&mut app, 'p');
    assert_eq!(app.session.current_farm.growing_crops, 1);
    assert!(screen_has(&app, &seed));

    // Fast-forward past maturity with [T] (market rotation span) and harvest + sell.
    press(&mut app, 't');
    assert_eq!(app.session.current_farm.ready_to_harvest, 1);
    press(&mut app, 'h');
    assert_eq!(app.session.current_farm.total_crops, 1);
    let coins_before_sale = app.session.current_farm.coins;
    press(&mut app, 's');
    assert!(app.session.current_farm.coins > coins_before_sale);
}

fn screen_has(app: &App, needle: &str) -> bool {
    render(app).contains(needle)
}

#[test]
fn rejected_actions_leave_a_warning_notice_and_state_unchanged() {
    let mut app = test_app();
    let before = app.session.current_farm.clone();
    press(&mut app, 'h');
    assert_eq!(app.notice.title, "Rule Rejected (State Unchanged)");
    assert!(app.notice.message.contains("NothingToHarvest"));
    assert_eq!(app.session.current_farm.coins, before.coins);
}

#[test]
fn tabs_cycle_and_queue_tab_verifies_on_server_and_applies_overlay() {
    let mut app = test_app();
    app.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE));
    assert_eq!(app.active_tab, Tab::Inventory);
    app.handle_key(KeyEvent::new(KeyCode::F(3), KeyModifiers::NONE));
    assert_eq!(app.active_tab, Tab::Market);
    assert!(screen_has(&app, "Rotating Seed Market"));
    app.handle_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT));
    assert_eq!(app.active_tab, Tab::Inventory);

    app.handle_key(KeyEvent::new(KeyCode::F(4), KeyModifiers::NONE));
    press(&mut app, 'o');
    assert!(app.session.is_overlay_active("harvest-festival"));
    press(&mut app, 'v');
    let report = app.last_validation.clone().expect("validation report");
    assert!(report.is_valid, "{}", report.summary);
    let screen = render(&app);
    assert!(screen.contains("PASS"), "{screen}");
    assert!(screen.contains("Harvest Festival"), "{screen}");
}

#[test]
fn live_clock_makes_no_wasm_calls_on_idle_seconds_and_pause_toggles() {
    let mut app = test_app();
    press(&mut app, ' ');
    assert!(app.live_clock_running);
    let commands_before = app.session.recorded_commands().len();
    for _ in 0..30 {
        app.on_live_tick();
    }
    assert_eq!(app.session.display_tick, 30);
    assert_eq!(app.session.recorded_commands().len(), commands_before);

    press(&mut app, ' ');
    assert!(!app.live_clock_running);
    app.on_live_tick();
    assert_eq!(app.session.display_tick, 30);
}

#[test]
fn quit_keys_set_should_quit() {
    let mut app = test_app();
    press(&mut app, 'q');
    assert!(app.should_quit);
}

#[test]
fn save_archive_round_trips_between_app_instances() {
    let dir = std::env::temp_dir().join(format!("termfarm2-cli-test-{}", std::process::id()));
    let save = dir.join("session.wgqi");
    let catalog = || TermFarm2Catalog::load_default().unwrap();
    let args = |extra: &[&str]| -> Vec<String> {
        let mut v = vec!["--save".to_string(), save.to_string_lossy().to_string(), "--paused".to_string()];
        v.extend(extra.iter().map(|s| s.to_string()));
        v
    };

    let mut first = App::new(SessionController::new(catalog()), CliOptions::parse(&args(&["--new"])));
    press(&mut first, '1');
    let farm_after_buy = first.session.current_farm.clone();
    press(&mut first, 'q');
    assert!(save.is_file());

    let second = App::new(SessionController::new(catalog()), CliOptions::parse(&args(&[])));
    assert_eq!(second.notice.title, "Session Restored");
    assert_eq!(second.session.current_farm.coins, farm_after_buy.coins);
    assert_eq!(second.session.current_farm.seeds, farm_after_buy.seeds);

    let _ = std::fs::remove_dir_all(dir);
}
