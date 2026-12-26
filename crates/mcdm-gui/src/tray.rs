use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowMain,
    ToggleMain,
    NewDownload,
    PauseAll,
    ResumeAll,
    Quit,
}

pub struct TrayHandle {
    _tray: TrayIcon,
    rx: tokio::sync::mpsc::UnboundedReceiver<TrayAction>,
}

impl TrayHandle {
    pub fn try_recv(&mut self) -> Option<TrayAction> {
        self.rx.try_recv().ok()
    }
}

pub fn init_tray() -> Option<TrayHandle> {
    let icon_bytes = include_bytes!("../../../assets/icons/tray.png");
    let decoded = image::load_from_memory(icon_bytes).ok()?.into_rgba8();
    let (w, h) = decoded.dimensions();
    let icon = Icon::from_rgba(decoded.into_raw(), w, h).ok()?;

    let menu = Menu::new();
    let show = MenuItem::with_id("show", "Show / Goster", true, None);
    let new_dl = MenuItem::with_id("new", "New Download / Yeni Indirme", true, None);
    let pause_all = MenuItem::with_id("pause_all", "Pause All / Tumunu Duraklat", true, None);
    let resume_all = MenuItem::with_id("resume_all", "Resume All / Tumunu Surdur", true, None);
    let quit = MenuItem::with_id("quit", "Quit / Cikis", true, None);

    let _ = menu.append(&show);
    let _ = menu.append(&new_dl);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&pause_all);
    let _ = menu.append(&resume_all);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("MC Download Manager")
        .with_icon(icon)
        .build()
        .ok()?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let tx_menu = tx.clone();
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |ev: MenuEvent| {
        let action = match ev.id.0.as_str() {
            "show" => Some(TrayAction::ShowMain),
            "new" => Some(TrayAction::NewDownload),
            "pause_all" => Some(TrayAction::PauseAll),
            "resume_all" => Some(TrayAction::ResumeAll),
            "quit" => Some(TrayAction::Quit),
            _ => None,
        };
        if let Some(a) = action {
            let _ = tx_menu.send(a);
        }
    })));

    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = ev
        {
            let _ = tx.send(TrayAction::ToggleMain);
        }
    }));

    Some(TrayHandle { _tray: tray, rx })
}
