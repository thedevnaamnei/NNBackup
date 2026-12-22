#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::error::Error;

use iced::{Size, window};
use nnbackup_core::Store;

mod app;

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
        size: Size::new(680.0, 680.0),
        icon: Some(icon),
        #[cfg(target_os = "linux")]
        platform_specific: window::settings::PlatformSpecific {
            application_id: "nnbackup".into(),
            ..Default::default()
        },
        ..Default::default()
    };

    let store = Store::discover()?;
    iced::application(
        move || app::App::new(store.clone()),
        app::App::update,
        app::App::view,
    )
    .title("NNBackup")
    .window(settings)
    .subscription(app::App::subscription)
    .run()?;
    Ok(())
}
