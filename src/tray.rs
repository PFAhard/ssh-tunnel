use std::time::Duration;

use muda::{Menu, MenuItem, PredefinedMenuItem};
use tokio::sync::mpsc;
use tray_icon::{Icon, TrayIconBuilder, menu::MenuEvent};

pub enum Status {
    Connected,
    Error,
    Disconnected,
}

pub enum Command {
    Connect,
    Disconnect,
    Quit,
}

/// Run the tray icon message loop on the current thread (must be the main thread on Windows).
/// Blocks until the user selects Quit.
pub fn run(
    mut status_rx: mpsc::UnboundedReceiver<Status>,
    command_tx: mpsc::UnboundedSender<Command>,
) {
    let menu = Menu::new();
    let connect_item = MenuItem::new("Connect", true, None);
    let quit = MenuItem::new("Quit", true, None);
    menu.append_items(&[&connect_item, &PredefinedMenuItem::separator(), &quit])
        .expect("failed to build menu");

    let red = make_icon(210, 40, 40);
    let green = make_icon(40, 200, 80);

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("SSH Tunnel")
        .with_icon(red.clone())
        .build()
        .expect("failed to create tray icon");

    let connect_item_id = connect_item.id().clone();
    let quit_id = quit.id().clone();
    let mut is_connected = false;

    // Win32 message pump — required for tray icon to receive events on Windows
    run_message_loop(move || {
        // Handle menu clicks
        if let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == quit_id {
                command_tx.send(Command::Quit).ok();
                return true; // signal to exit loop
            } else if event.id == connect_item_id {
                if is_connected {
                    command_tx.send(Command::Disconnect).ok();
                } else {
                    command_tx.send(Command::Connect).ok();
                }
            }
        }

        // Update icon and menu item from status channel
        while let Ok(status) = status_rx.try_recv() {
            match status {
                Status::Connected => {
                    tray.set_icon(Some(green.clone())).ok();
                    connect_item.set_text("Disconnect");
                    is_connected = true;
                }
                Status::Error | Status::Disconnected => {
                    tray.set_icon(Some(red.clone())).ok();
                    connect_item.set_text("Connect");
                    is_connected = false;
                }
            }
        }

        false // keep running
    });
}

fn make_icon(r: u8, g: u8, b: u8) -> Icon {
    const SIZE: u32 = 16;
    let center = SIZE as f32 / 2.0;
    let radius = center - 1.0;
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 + 0.5 - center;
            let dy = y as f32 + 0.5 - center;
            let alpha = if (dx * dx + dy * dy).sqrt() <= radius { 255 } else { 0 };
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    Icon::from_rgba(rgba, SIZE, SIZE).expect("invalid icon")
}

/// Platform-specific message pump.
/// `callback` is called on each iteration; returning `true` exits the loop.
#[cfg(target_os = "windows")]
fn run_message_loop(mut callback: impl FnMut() -> bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
    };

    loop {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    return;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if callback() {
            return;
        }

        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(not(target_os = "windows"))]
fn run_message_loop(mut callback: impl FnMut() -> bool) {
    loop {
        if callback() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
