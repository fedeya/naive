use crossterm::event::{Event, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
#[tokio::test]
async fn first_click_after_switching_fonts_uses_the_new_image_edge() {
    use crate::{Input, Tui, View};
    use naive_client::{App, Msg};
    use naive_runtime::config::Source;
    use tokio::sync::{mpsc, oneshot};

    let mut app = App::default();
    app.open("/project".into());
    let mut runtime = Source::Bundled.load().unwrap().runtime;
    let (tx, rx) = mpsc::channel(4);
    let mut tui = Tui::new(rx);
    for (id, cell) in [(1, (10, 24)), (2, (20, 40))] {
        tui.attach_view(
            id,
            View {
                size: ratatui::layout::Size::new(100, 40),
                cell: Some(cell),
                directory: "/".into(),
                notice: None,
                clipboard: mpsc::channel(1).0,
                close: oneshot::channel().0,
            },
        );
    }
    runtime
        .run_action(
            &mut app,
            "naive.eval",
            "run",
            r#"
            naive.ui.float { width = 100, height = 40, view = naive.ui.image {
              thumbnail = { columns = 1, rows = 1, rgba = "AAAAAA==" },
              on_click = function(row) clicked = row end,
            }}
        "#,
        )
        .unwrap();
    tui.draw(&mut app, &mut runtime);
    for (column, row) in [(1, 5), (2, 7)] {
        tx.try_send(Input::Event(
            1,
            Event::Mouse(MouseEvent {
                column,
                row,
                kind: MouseEventKind::Down(MouseButton::Left),
                modifiers: KeyModifiers::NONE,
            }),
        ))
        .ok()
        .unwrap();
    }
    assert!(tui.next_command(&mut app).await.is_none());
    tui.draw(&mut app, &mut runtime);
    let command = tokio::time::timeout(
        std::time::Duration::from_secs(1),
        tui.next_command(&mut app),
    )
    .await
    .unwrap()
    .unwrap();
    runtime.update(&mut app, Msg::Command(command));
    let (_, row) = runtime
        .run_action(&mut app, "naive.eval", "run", "=clicked")
        .unwrap();
    assert_eq!(row, "8");
}
