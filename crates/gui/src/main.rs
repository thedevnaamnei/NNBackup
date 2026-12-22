#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::convert::Infallible;
use std::error::Error;

use iced::widget::{center, column, text};
use iced::{Alignment, Element, Size, window};

fn main() -> Result<(), Box<dyn Error>> {
    let pixels = image::load_from_memory_with_format(
        include_bytes!("../../../assets/nnbackup.png"),
        image::ImageFormat::Png,
    )?
    .thumbnail(256, 256)
    .into_rgba8();
    let (width, height) = pixels.dimensions();
    let icon = window::icon::from_rgba(pixels.into_raw(), width, height)?;
    let settings = window::Settings {
        size: Size::new(640.0, 420.0),
        icon: Some(icon),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "nnbackup".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    iced::application(|| (), |_: &mut (), _: Infallible| {}, view)
        .title("NNBackup")
        .window(settings)
        .run()?;
    Ok(())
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
