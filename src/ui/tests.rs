use super::*;

fn render(ctx: &Context, app: &mut App, events: Vec<Event>) {
    let raw = RawInput {
        screen_rect: Some(rect(0., 0., 1380., 856.)),
        events,
        ..Default::default()
    };
    let _ = ctx.run(raw, |c| app.draw(c));
}

fn click(ctx: &Context, app: &mut App, x: f32, y: f32) {
    let pos = pos2(x, y);
    for pressed in [true, false] {
        let ev = Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::default(),
        };
        render(ctx, app, vec![Event::PointerMoved(pos), ev]);
    }
    render(ctx, app, vec![]);
}

#[test]
fn offline_navigation_and_filters() {
    let c = Context::default();
    let mut app = App::new(&c);
    render(&c, &mut app, vec![]);
    click(&c, &mut app, 600., 239.);
    assert_eq!(app.selected, 42);
    click(&c, &mut app, 1115., 415.);
    assert_eq!(app.page, 3);
    click(&c, &mut app, 66., 108.);
    assert_eq!(app.page, 0);
    click(&c, &mut app, 1260., 415.);
    assert_eq!((app.page, app.node_filter), (1, Some(42)));
    click(&c, &mut app, 1285., 100.);
    assert!(app.frozen.is_some());
    click(&c, &mut app, 60., 212.);
    assert_eq!(app.page, 2);
    assert!(app.frozen.is_none() && app.node_filter.is_none());
    click(&c, &mut app, 60., 316.);
    assert_eq!(app.page, 4);
    assert!(app.link.is_none() && app.monitor.pending.is_empty());
}

#[test]
fn playback_controls_are_isolated_from_hardware() {
    let c = Context::default();
    let mut app = App::new(&c);
    render(&c, &mut app, vec![]);
    click(&c, &mut app, 1170., 36.);
    assert!(app.replay.paused);
    let t = app.monitor.now;
    app.advance(2.);
    assert_eq!(t, app.monitor.now);
    click(&c, &mut app, 1110., 36.);
    assert!(app.monitor.now < 1. && !app.replay.paused);
    app.advance(31.);
    assert!(app.monitor.now > 30. && app.link.is_none() && app.monitor.errors == 0);
    app.load(capture::read(capture::DEMO).unwrap(), "test".into(), false);
    app.advance(40.);
    assert!(app.replay.paused && app.monitor.now == 30.);
    assert_eq!(app.monitor.sent, 0);
}

#[test]
fn message_toolbar_keeps_snapshot_across_expansion() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    render(&ctx, &mut app, vec![]);
    click(&ctx, &mut app, 661., 477.);
    assert_eq!(app.message_tab, 4);
    click(&ctx, &mut app, 1259., 477.);
    assert!(app.light_messages);
    click(&ctx, &mut app, 1298., 477.);
    let frozen = app.frozen.as_ref().unwrap().len();
    app.advance(1.);
    assert!(app.monitor.rows.len() > frozen);
    click(&ctx, &mut app, 1340., 477.);
    assert_eq!((app.page, app.message_tab), (1, 4));
    assert_eq!(app.frozen.as_ref().unwrap().len(), frozen);
    click(&ctx, &mut app, 1285., 100.);
    assert!(app.frozen.is_none());
    click(&ctx, &mut app, 68., 316.);
    assert_eq!((app.page, app.message_tab), (4, 0));
    assert!(app.light_messages);
    assert!(app.link.is_none() && app.monitor.pending.is_empty());
}

#[test]
fn small_window_selects_last_node_and_opens_its_signal() {
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    let draw = |app: &mut App, events| {
        let input = RawInput {
            screen_rect: Some(rect(0., 0., 1040., 730.)),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |c| app.draw(c));
    };
    draw(&mut app, vec![]);
    for pos in [pos2(350., 367.), pos2(860., 298.)] {
        for pressed in [true, false] {
            draw(
                &mut app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::default(),
                    },
                ],
            );
        }
        draw(&mut app, vec![]);
    }
    assert_eq!(app.selected, 83);
    assert_eq!(app.page, 2);
    assert!(app.signal.starts_with("#83  "));
}

#[test]
fn copy_tracks_the_message_under_the_pointer_on_press() {
    use dronecan_gui_tool::wire::hex;
    let ctx = Context::default();
    let mut app = App::new(&ctx);
    app.replay.paused = true;
    render(&ctx, &mut app, vec![]);
    let pos = pos2(625., 557.);
    let trigger = |app: &mut App, pressed: bool| {
        let input = RawInput {
            screen_rect: Some(rect(0., 0., 1380., 856.)),
            events: vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::default(),
                },
            ],
            ..Default::default()
        };
        ctx.run(input, |c| app.draw(c))
    };
    let original = hex(&app.monitor.rows.back().unwrap().payload);
    let _ = trigger(&mut app, true);
    app.replay.paused = false;
    app.advance(0.1);
    app.replay.paused = true;
    assert_ne!(original, hex(&app.monitor.rows.back().unwrap().payload));
    let result = trigger(&mut app, false);
    assert!(
        result
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,OutputCommand::CopyText(s) if *s==original))
    );
}
