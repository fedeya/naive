use super::*;

#[test]
fn a_broken_dialog_closes_and_reports_the_error() {
    for (view, expected) in [
        ("error('bad render')", "bad render"),
        (
            "return { width = 9, height = 9, view = { kind = 'list' } }",
            "Unknown float view",
        ),
    ] {
        let config = parse(&format!(
            r#"naive.keymap.set("n", "P", function()
              naive.ui.float({{ render = function() {view} end }})
            end)"#
        ))
        .unwrap();
        let (mut runtime, mut app) = (config.runtime, App::default());
        run(&mut runtime, &mut app, window_key(&config.keymap, "P"));
        assert!(runtime.float(&mut app, 80, 24).is_none());
        assert!(app.float().is_none());
        assert!(app.notice().unwrap().contains(expected));
    }
}
