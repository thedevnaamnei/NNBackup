#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::convert::Infallible;

use iced::widget::{center, column, text};
use iced::{Alignment, Element, Size};

fn main() -> iced::Result {
    iced::application(|| (), |_: &mut (), _: Infallible| {}, view)
        .title("NNBackup")
        .window_size(Size::new(640.0, 420.0))
        .run()
}

fn view(_: &()) -> Element<'_, Infallible> {
    center(
        column![
            text("NNBackup").size(32),
            text("Backup job configuration is under development."),
        ]
        .align_x(Alignment::Center)
        .spacing(12),
    )
    .padding(24)
    .into()
}
