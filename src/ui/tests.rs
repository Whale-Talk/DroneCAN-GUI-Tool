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
    click(&c, &mut app, 600., 356.);
    assert_eq!(app.selected, 42);
    click(&c, &mut app, 1115., 545.);
    assert_eq!(app.page, 3);
    click(&c, &mut app, 66., 148.);
    assert_eq!(app.page, 0);
    click(&c, &mut app, 1260., 545.);
    assert_eq!((app.page, app.node_filter), (1, Some(42)));
    click(&c, &mut app, 1285., 123.);
    assert!(app.frozen.is_some());
    click(&c, &mut app, 60., 250.);
    assert_eq!(app.page, 2);
    assert!(app.frozen.is_none() && app.node_filter.is_none());
    click(&c, &mut app, 60., 350.);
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
