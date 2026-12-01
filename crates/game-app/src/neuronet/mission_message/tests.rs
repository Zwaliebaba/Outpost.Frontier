use super::*;
use neuron_client::ui::widescreen::Surface;

fn ui() -> Ui {
    let mut ui = Ui::new(Surface::new(1024, 768));
    register(&mut ui.factory);
    super::super::main_button::register(&mut ui.factory);
    ui
}

fn names(ui: &Ui, id: NodeId) -> Vec<String> {
    ui.children(id)
        .into_iter()
        .filter_map(|c| ui.node(c))
        .map(|n| String::from_utf8_lossy(n.name()).into_owned())
        .collect()
}

fn window(ui: &Ui, id: NodeId) -> &NeuroNetMissionMessage {
    ui.widget::<NeuroNetMissionMessage>(id).expect("the window")
}

fn pop_up(ui: &mut Ui, buttons: u32, docked: bool) -> NodeId {
    let w = NeuroNetMissionMessage::pop_up(FmtStr::default(), FmtStr::default(), buttons, docked);
    open(ui, w).expect("the window")
}

#[test]
fn a_pop_up_in_space_pauses_and_makes_its_buttons_in_order() {
    let mut ui = ui();
    ui.cursor_drawn = false;
    let id = pop_up(&mut ui, 0xf, false);
    assert_eq!(find(&ui), Some(id));
    assert_eq!(
        names(&ui, id),
        [
            "MissionMessageTitle",
            "MMYesButton",
            "MMYesText",
            "MMNoButton",
            "MMNoText",
            "MMLaterButton",
            "MMLaterText",
            "MissionCloseButton",
            "MMOkButton",
            "MMOkText",
            "MissionMessageText",
        ]
    );
    let w = window(&ui, id);
    assert!(w.paused_game && !w.saved_cursor_draw_flag);
    assert!(ui.cursor_drawn);
    let n = ui.node(id).expect("the node");
    assert_eq!((n.draw_layer, n.draw_sub_layer), (1, 6));
}

#[test]
fn a_docked_pop_up_without_buttons_has_no_close_box_and_does_not_pause() {
    let mut ui = ui();
    ui.cursor_drawn = false;
    let id = pop_up(&mut ui, 0, true);
    assert_eq!(
        names(&ui, id),
        ["MissionMessageTitle", "MissionMessageText"]
    );
    let w = window(&ui, id);
    assert!(!w.paused_game && w.close_button.is_none());
    // The cursor is drawn all the same.
    assert!(ui.cursor_drawn);
    // A click from anything else is not taken.
    let title = w.title.expect("the title");
    assert!(!click(&mut ui, id, title));
    assert_eq!(
        take_outcome(&mut ui, id).map(|o| o.0),
        Some(Outcome::default())
    );
}

#[test]
fn each_button_answers_with_its_bit() {
    for (pick, answer) in [(0, 1), (1, 2), (2, 4), (3, 8), (4, 8)] {
        let mut ui = ui();
        let id = pop_up(&mut ui, 0xf, true);
        let w = window(&ui, id);
        let button = [
            w.yes_button,
            w.no_button,
            w.later_button,
            w.ok_button,
            w.close_button,
        ][pick]
            .expect("the button");
        assert!(click(&mut ui, id, button));
        // A closed window takes no second click.
        assert!(!click(&mut ui, id, button));
        let (outcome, paused, _) = take_outcome(&mut ui, id).expect("the window");
        assert_eq!(
            outcome,
            Outcome {
                answers: vec![answer],
                screen_down: true,
                closed: true,
            }
        );
        assert!(!paused);
    }
}

#[test]
fn an_open_bar_panel_takes_an_unpaused_pop_up_down_with_later() {
    for paused in [false, true] {
        let mut ui = ui();
        let mut bar = None;
        super::super::main_button::system_init(&mut ui, &mut bar, true, true);
        let bar = bar.expect("the bar");
        let id = pop_up(&mut ui, 1, !paused);
        let button = ui.children(bar)[0];
        if let Some(b) = ui.widget_mut::<super::super::main_button::NnMainButton>(bar) {
            b.open_button = Some(button);
        }
        ui.update_all(0.0);
        let (outcome, was_paused, _) = take_outcome(&mut ui, id).expect("the window");
        assert_eq!(was_paused, paused);
        let expected = if paused {
            Outcome::default()
        } else {
            Outcome {
                answers: vec![BUTTON_LATER],
                screen_down: false,
                closed: true,
            }
        };
        assert_eq!(outcome, expected);
    }
}
