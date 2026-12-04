use super::*;
use neuron_client::ui::services::UiServices;
use neuron_client::ui::widescreen::Surface;

struct InFlight;
impl UiServices for InFlight {
    fn player_ship(&mut self) -> bool {
        true
    }
}

fn ui() -> Ui {
    let mut ui = Ui::new(Surface::new(1024, 768));
    ui.services = Box::new(InFlight);
    ui.cursor_drawn = true;
    register(&mut ui.factory);
    super::super::main_button::register(&mut ui.factory);
    ui
}

fn banner(ui: &Ui, id: NodeId) -> &MissionObjectiveWindow {
    ui.widget::<MissionObjectiveWindow>(id).expect("the banner")
}

/// The banner's end as it asked the client (decision O70), other
/// requests (the bar's tick) left out.
fn banner_end(ui: &mut Ui) -> Vec<ClientRequest> {
    let mut out = Vec::new();
    ui.drain_requests(&mut |_, r| {
        if let Ok(r) = r.downcast::<ClientRequest>()
            && matches!(*r, ClientRequest::EndObjectiveBanner { .. })
        {
            out.push(*r);
        }
    });
    out
}

fn text_of(ui: &Ui, id: NodeId) -> String {
    let t = banner(ui, id).text.expect("the text");
    let w = ui.widget::<TextControlWidget>(t).expect("a text control");
    String::from_utf16_lossy(w.text.text.text().unwrap_or_default())
}

#[test]
fn the_banner_shows_the_objective_upper_cased_on_one_line() {
    let mut ui = ui();
    let text: Vec<u16> = "Go to\nPlanet Manhattan".encode_utf16().collect();
    let id = open(&mut ui, false, 0.0, &text).expect("the banner");
    assert_eq!(find(&ui), Some(id));
    assert_eq!(text_of(&ui, id), "GO TOPLANET MANHATTAN");
    // No flight out of the button after a short idle.
    assert!(ui.find_by_name(MOVE_FROM_CLASS).is_none());
    let id2 = {
        let mut ui = super::tests::ui();
        open(&mut ui, false, 0.6, &[]).expect("the banner");
        ui.find_by_name(MOVE_FROM_CLASS).is_some()
    };
    assert!(id2, "after more than half a second idle the icon flies out");
}

#[test]
fn the_banner_fades_in_holds_and_fades_out_then_pops_its_objective() {
    let mut ui = ui();
    let id = open(&mut ui, false, 0.0, &[]).expect("the banner");
    let mut frames = 0;
    while !banner(&ui, id).closed {
        ui.update_all(0.05);
        frames += 1;
        assert!(frames < 200, "the banner never ends");
    }
    // Fade-in at 0.1 a frame (11 frames), hold 2.5 s, fade-out 1 s.
    assert!((80..=90).contains(&frames), "{frames} frames");
    assert_eq!(
        banner_end(&mut ui),
        [ClientRequest::EndObjectiveBanner {
            window: id,
            pop: true
        }]
    );
    // Once closed it asks nothing more.
    ui.update_all(0.05);
    assert_eq!(banner_end(&mut ui), []);
}

#[test]
fn an_open_bar_panel_cuts_the_banner_short_and_keeps_the_objective() {
    let mut ui = ui();
    let mut bar = None;
    super::super::main_button::system_init(&mut ui, &mut bar, true, true);
    let bar = bar.expect("the bar");
    let id = open(&mut ui, false, 0.0, &[]).expect("the banner");
    ui.update_all(0.05);
    assert!(banner(&ui, id).fading_in);
    let button = ui.children(bar)[0];
    if let Some(b) = ui.widget_mut::<super::super::main_button::NnMainButton>(bar) {
        b.open_button = Some(button);
    }
    ui.update_all(0.05);
    let b = banner(&ui, id);
    assert!(b.interrupted && !b.fading_in && !b.holding);
    while !banner(&ui, id).closed {
        ui.update_all(0.05);
    }
    assert_eq!(
        banner_end(&mut ui),
        [ClientRequest::EndObjectiveBanner {
            window: id,
            pop: false
        }]
    );
}

#[test]
fn the_icon_flies_into_the_button_and_the_window_goes() {
    let mut ui = ui();
    on_banner_deleted(&mut ui, false);
    assert!(ui.find_by_name(MOVE_TO_CLASS).is_none());
    on_banner_deleted(&mut ui, true);
    let id = ui.find_by_name(MOVE_TO_CLASS).expect("the flight");
    let icon = ui
        .widget::<MissionLogMove>(id)
        .and_then(|m| m.icon)
        .expect("the icon");
    assert_eq!(
        ui.node(icon).map(|n| n.name().to_vec()),
        Some(b"DummyMissionLog".to_vec())
    );
    // A second one is not made while it flies.
    on_banner_deleted(&mut ui, true);
    for _ in 0..10 {
        ui.update_all(0.05);
    }
    assert!(ui.find_by_name(MOVE_TO_CLASS).is_none());
}
