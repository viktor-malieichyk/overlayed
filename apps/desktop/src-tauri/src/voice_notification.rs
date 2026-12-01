#[cfg(windows)]
fn history_scheme(config: &tauri::Config) -> String {
  format!(
    "universaloverlay-{}-history",
    config.identifier.replace('.', "-")
  )
}

#[cfg(windows)]
fn history_url(config: &tauri::Config) -> String {
  format!("{}://history", history_scheme(config))
}

pub fn is_history_launch(app: &tauri::AppHandle, argument: &str) -> bool {
  #[cfg(windows)]
  return argument.strip_suffix('/').unwrap_or(argument) == history_url(app.config());
  #[cfg(not(windows))]
  {
    let _ = (app, argument);
    false
  }
}

#[cfg(windows)]
async fn windows_sender(app: &tauri::AppHandle) -> Result<&'static String, String> {
  use std::ffi::OsString;
  use tauri::Manager;
  use tokio::sync::OnceCell;
  use winreg::{enums::HKEY_CURRENT_USER, RegKey};

  static SENDER: OnceCell<String> = OnceCell::const_new();

  SENDER
    .get_or_try_init(|| async {
      let config = app.config();
      let name = config.product_name.as_deref().unwrap_or("UniversalOverlay");
      // Give Windows a fresh notification sender without changing Tauri's
      // bundle identifier, which also determines the settings directory.
      let app_id = format!("{}.VoiceNotifications", config.identifier);
      let directory = app
        .path()
        .app_local_data_dir()
        .map_err(|error| error.to_string())?;
      let icon_path = directory.join("voice-notification-icon.png");
      tokio::fs::create_dir_all(&directory)
        .await
        .map_err(|error| error.to_string())?;
      tokio::fs::write(&icon_path, include_bytes!("../icons/stable/128x128.png"))
        .await
        .map_err(|error| error.to_string())?;

      let user = RegKey::predef(HKEY_CURRENT_USER);
      let (protocol, _) = user
        .create_subkey(format!(r"Software\Classes\{}", history_scheme(config)))
        .map_err(|error| error.to_string())?;
      let (open, _) = protocol
        .create_subkey(r"shell\open\command")
        .map_err(|error| error.to_string())?;
      let exe = std::env::current_exe().map_err(|error| error.to_string())?;
      let mut command = OsString::from("\"");
      command.push(exe);
      command.push("\" \"%1\"");
      open
        .set_value("", &command)
        .and_then(|_| protocol.set_value("", &format!("URL:{name} History")))
        .and_then(|_| protocol.set_value("URL Protocol", &""))
        .map_err(|error| error.to_string())?;

      let (sender, _) = user
        .create_subkey(format!(r"Software\Classes\AppUserModelId\{app_id}"))
        .map_err(|error| error.to_string())?;
      sender
        .set_value("DisplayName", &name)
        .and_then(|_| sender.set_value("IconUri", &icon_path.as_os_str()))
        .map_err(|error| error.to_string())?;
      Ok(app_id)
    })
    .await
}

#[cfg(windows)]
fn show_windows_toast(
  app_id: &str,
  launch: &str,
  title: &str,
  body: &str,
  avatar: Option<&tauri::Url>,
) -> windows::core::Result<()> {
  use windows::{
    core::{h, HSTRING},
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
  };

  let xml = XmlDocument::new()?;
  xml.LoadXml(h!(
    r#"<toast activationType="protocol"><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#
  ))?;
  xml
    .DocumentElement()?
    .SetAttribute(h!("launch"), &HSTRING::from(launch))?;
  let lines = xml.GetElementsByTagName(h!("text"))?;
  for (index, text) in [(0, title), (1, body)] {
    let node = xml.CreateTextNode(&HSTRING::from(text))?;
    lines.Item(index)?.AppendChild(&node)?;
  }
  if let Some(avatar) = avatar {
    let image = xml.CreateElement(h!("image"))?;
    image.SetAttribute(h!("placement"), h!("appLogoOverride"))?;
    image.SetAttribute(h!("hint-crop"), h!("circle"))?;
    image.SetAttribute(h!("src"), &HSTRING::from(avatar.as_str()))?;
    xml
      .GetElementsByTagName(h!("binding"))?
      .Item(0)?
      .AppendChild(&image)?;
  }
  let notification = ToastNotification::CreateToastNotification(&xml)?;
  ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?.Show(&notification)
}

#[tauri::command]
pub async fn show_voice_notification(
  app: tauri::AppHandle,
  title: String,
  body: String,
  user_id: String,
  avatar_hash: Option<String>,
  discriminator: Option<String>,
) -> Result<(), String> {
  #[cfg(windows)]
  {
    use std::time::Duration;
    use tauri::Manager;
    use tauri_plugin_http::reqwest::Client;

    let default_avatar = match discriminator
      .as_deref()
      .and_then(|value| value.parse::<u16>().ok())
    {
      Some(value) if value != 0 => u64::from(value % 5),
      _ => (user_id.parse::<u64>().unwrap_or_default() >> 22) % 6,
    };
    let custom_avatar = avatar_hash.as_deref().filter(|hash| {
      !hash.is_empty()
        && hash.len() <= 34
        && hash.bytes().all(|c| c.is_ascii_hexdigit() || c == b'_')
        && !user_id.is_empty()
        && user_id.len() <= 20
        && user_id.bytes().all(|c| c.is_ascii_digit())
    });
    let (name, url) = match custom_avatar {
      Some(hash) => (
        format!("{user_id}-{hash}.png"),
        format!("https://cdn.discordapp.com/avatars/{user_id}/{hash}.png?size=64"),
      ),
      None => (
        format!("default-{default_avatar}.png"),
        format!("https://cdn.discordapp.com/embed/avatars/{default_avatar}.png"),
      ),
    };

    let image = async {
      let cache = app
        .path()
        .app_cache_dir()
        .ok()?
        .join("notification-avatars");
      tokio::fs::create_dir_all(&cache).await.ok()?;
      let path = cache.join(name);
      if !path.is_file() {
        let response = Client::builder()
          .timeout(Duration::from_secs(3))
          .build()
          .ok()?
          .get(url)
          .send()
          .await
          .ok()?
          .error_for_status()
          .ok()?;
        let bytes = response.bytes().await.ok()?;
        tokio::fs::write(&path, bytes).await.ok()?;
      }
      Some(path)
    }
    .await;

    let app_id = windows_sender(&app).await?;
    let avatar = image.and_then(|path| tauri::Url::from_file_path(path).ok());
    show_windows_toast(
      app_id,
      &history_url(app.config()),
      &title,
      &body,
      avatar.as_ref(),
    )
    .map_err(|error| error.to_string())
  }
  #[cfg(not(windows))]
  {
    let _ = (app, title, body, user_id, avatar_hash, discriminator);
    Err("Windows toast unavailable".into())
  }
}
