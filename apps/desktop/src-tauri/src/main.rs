#![cfg_attr(
  all(not(debug_assertions), target_os = "windows"),
  windows_subsystem = "windows"
)]
#![allow(unused_must_use)]

mod app_handle;
mod commands;
mod constants;
mod hotkeys;
mod placement;
mod tray;
mod voice_notification;
mod window_custom;
#[cfg(windows)]
mod windows_icons;

use crate::commands::*;
use constants::*;
use log::{debug, info};
use std::{
  str::FromStr,
  sync::{atomic::AtomicBool, Mutex},
};
use tauri::{generate_handler, menu::Menu, LogicalSize, Manager, Wry};
use tauri_plugin_log::{Target, TargetKind};
use tauri_plugin_window_state::{AppHandleExt, StateFlags};
use tray::Tray;
use window_custom::WebviewWindowExt;

#[cfg(target_os = "macos")]
use app_handle::AppHandleExt as MacAppHandleExt;

#[cfg(target_os = "macos")]
use window_custom::macos::WebviewWindowExtMacos;

#[cfg(target_os = "macos")]
use system_notification::WorkspaceListener;

#[cfg(target_os = "macos")]
use tauri::WebviewWindow;

pub struct Pinned(AtomicBool);

#[derive(Clone, Copy, Default, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarHideMode {
  Never,
  Pinned,
  #[default]
  Always,
}

pub struct TrayMenu(Mutex<Menu<Wry>>);

#[cfg(target_os = "macos")]
fn apply_macos_specifics(window: &WebviewWindow) {
  use tauri::{AppHandle, Wry};
  use tauri_nspanel::ManagerExt;

  window.remove_shadow();

  window.set_float_panel(constants::OVERLAYED_NORMAL_LEVEL);

  let app_handle = window.app_handle();

  app_handle.listen_workspace(
    "NSWorkspaceDidActivateApplicationNotification",
    |app_handle| {
      let bundle_id = AppHandle::<Wry>::frontmost_application_bundle_id();

      if let Some(bundle_id) = bundle_id {
        let is_league_of_legends = bundle_id == "com.riotgames.LeagueofLegends.GameClient";

        let panel = app_handle.get_webview_panel(MAIN_WINDOW_NAME).unwrap();

        panel.set_level(if is_league_of_legends {
          constants::HIGHER_LEVEL_THAN_LEAGUE
        } else {
          constants::OVERLAYED_NORMAL_LEVEL
        });
      }
    },
  );
}

fn main() {
  let flags = StateFlags::POSITION | StateFlags::SIZE;
  let window_state_plugin = tauri_plugin_window_state::Builder::default()
    .with_state_flags(flags)
    .with_denylist(&[placement::DISPLAY_PREVIEW_WINDOW]);
  let log_level = std::env::var("LOG_LEVEL").unwrap_or_else(|_| "info".to_string());

  let log_level_filter = log::LevelFilter::from_str(&log_level).unwrap_or(log::LevelFilter::Info);

  let log_plugin_builder = tauri_plugin_log::Builder::new()
    .targets([Target::new(TargetKind::LogDir { file_name: None })])
    .level_for("universaloverlay", log_level_filter)
    .level_for("reqwest", log_level_filter)
    .level_for("notify", log::LevelFilter::Off)
    .level_for("tokio_tungstenite", log::LevelFilter::Off)
    .level_for("tungstenite", log::LevelFilter::Off)
    .level_for("tao", log::LevelFilter::Off);

  let mut app = tauri::Builder::default()
    .plugin(tauri_plugin_notification::init())
    .plugin(tauri_plugin_updater::Builder::new().build())
    .plugin(window_state_plugin.build())
    .plugin(tauri_plugin_websocket::init())
    .plugin(tauri_plugin_fs::init())
    .plugin(tauri_plugin_process::init())
    .plugin(tauri_plugin_shell::init())
    .plugin(tauri_plugin_os::init())
    .plugin(tauri_plugin_http::init())
    .plugin(tauri_plugin_opener::init())
    .plugin(log_plugin_builder.build());

  #[cfg(any(windows, not(debug_assertions)))]
  {
    app = app.plugin(tauri_plugin_single_instance::init(|app, arguments, _| {
      let history = arguments
        .iter()
        .skip(1)
        .any(|argument| voice_notification::is_history_launch(app, argument));
      if let Err(error) = commands::show_settings(app, history) {
        log::warn!("Could not bring settings forward after a second launch: {error}");
      }
    }));
  }

  #[cfg(windows)]
  {
    let handled = AtomicBool::new(false);
    app = app.on_page_load(move |webview, payload| {
      if webview.label() != SETTINGS_WINDOW_NAME
        || payload.event() != tauri::webview::PageLoadEvent::Finished
        || handled.swap(true, std::sync::atomic::Ordering::Relaxed)
      {
        return;
      }
      let app = webview.app_handle();
      if std::env::args_os().skip(1).any(|argument| {
        argument
          .to_str()
          .is_some_and(|argument| voice_notification::is_history_launch(app, argument))
      }) {
        if let Err(error) = commands::show_settings(app, true) {
          log::warn!("Could not open history after notification launch: {error}");
        }
      }
    });
  }

  #[cfg(desktop)]
  if hotkeys::supported() {
    app = app.plugin(tauri_plugin_global_shortcut::Builder::new().build());
  }

  #[cfg(target_os = "macos")]
  {
    app = app.plugin(tauri_nspanel::init());
  }

  app = app
    .manage(Pinned(AtomicBool::new(false)))
    .manage(tray::TrayLanguage::default())
    .manage(Mutex::new(TaskbarHideMode::default()))
    .manage(placement::PlacementState::default())
    .manage(hotkeys::HotkeysState::default())
    .manage(hotkeys::OverlayVisibility::default())
    .setup(move |app| {
      debug!("starting app...");
      let config_dir = app.path().app_config_dir()?;
      if let Err(error) = std::fs::create_dir_all(&config_dir) {
        log::warn!("Could not create the settings directory: {error}");
      }

      let window = app.get_webview_window(MAIN_WINDOW_NAME).unwrap();
      let settings = app.get_webview_window(SETTINGS_WINDOW_NAME).unwrap();

      #[cfg(windows)]
      for app_window in [&window, &settings] {
        if let Err(error) = windows_icons::refresh_window_icons(app_window) {
          log::warn!("Could not set window icons: {error}");
        }
      }

      info!("Log level set to: {log_level}");
      // the window should always be on top
      #[cfg(not(target_os = "macos"))]
      window.set_always_on_top(true);

      // set the document title for the main window
      // TODO: we could just get the tauri window title in js as an alternative?
      window.set_document_title("UniversalOverlay - Main");

      // set the document title for the settings window
      settings.set_document_title("UniversalOverlay - Settings");

      // setting this seems to fix windows somehow
      // NOTE: this might be a bug?
      window.set_decorations(false);
      window.set_shadow(false);

      // add mac things
      #[cfg(target_os = "macos")]
      apply_macos_specifics(&window);

      // Open dev tools only when in dev mode
      #[cfg(debug_assertions)]
      {
        window.open_devtools();
        settings.open_devtools();
      }

      // update the system tray
      Tray::update_tray(app.app_handle())?;

      // NOTE: always force settings window to be a certain size
      settings.set_size(LogicalSize {
        width: SETTINGS_WINDOW_WIDTH,
        height: SETTINGS_WINDOW_HEIGHT,
      });

      Ok(())
    })
    .invoke_handler(generate_handler![
      voice_notification::show_voice_notification,
      get_initial_language,
      hotkeys::toggle_pin,
      get_pin,
      hotkeys::set_pin,
      open_devtools,
      open_overlay_devtools,
      simulate_error_screen,
      close_settings,
      open_settings,
      set_taskbar_hide_mode,
      tray::set_speaking_only_checked,
      tray::set_tray_language,
      open_config_dir,
      placement::get_monitors,
      placement::preview_display,
      placement::apply_placement,
      placement::release_placement,
      hotkeys::set_hotkeys,
      hotkeys::get_hotkeys,
      hotkeys::suspend_hotkeys,
      hotkeys::record_hotkey,
      hotkeys::set_overlay_visible,
      hotkeys::set_overlay_connection,
    ]);

  app
    .build(tauri::generate_context!())
    .expect("An error occured while running the app!")
    .run(|app, event| {
      use tauri::WindowEvent as WEvent;

      if let tauri::RunEvent::WindowEvent {
        event: we, label, ..
      } = event
      {
        match we {
          WEvent::CloseRequested { api, .. } => {
            if label == SETTINGS_WINDOW_NAME {
              let win = app.get_webview_window(label.as_str()).unwrap();
              win.hide().unwrap();
            }

            if label == MAIN_WINDOW_NAME {
              // Save state on close
              app.save_window_state(StateFlags::POSITION | StateFlags::SIZE);
              std::process::exit(0);
            } else {
              api.prevent_close();
            }
          }

          WEvent::Resized(_) | WEvent::Moved(_) => {
            if label == MAIN_WINDOW_NAME && !app.state::<placement::PlacementState>().is_active() {
              // Also save state whenever the main window is moved or resized so
              // we persist the latest bounds even if the process is terminated
              app.save_window_state(StateFlags::POSITION | StateFlags::SIZE);
            }
          }

          #[cfg(windows)]
          WEvent::ScaleFactorChanged { .. }
            if label == MAIN_WINDOW_NAME || label == SETTINGS_WINDOW_NAME =>
          {
            if let Some(window) = app.get_webview_window(&label) {
              if let Err(error) = windows_icons::refresh_window_icons(&window) {
                log::warn!("Could not refresh window icons: {error}");
              }
            }
            let pinned = app.state::<Pinned>().0.load(std::sync::atomic::Ordering::Relaxed);
            commands::update_tray_icon(app, pinned);
          }

          _ => {}
        }
      }
    });

  debug!("app started succesfully!");
}
