#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
};

use eframe::{
    NativeOptions,
    egui::{IconData, ViewportBuilder},
};
use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle};
use tricurlatops::{
    model::Res,
    service::Service,
    store::at,
    ui::{App, Host},
};

/// The main window, for dialogs that must stay in front of it.
#[derive(Clone, Copy)]
struct Parent(RawWindowHandle, RawDisplayHandle);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: dialogs are opened only by the app, and the app lives no longer than its window.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}
impl HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: dialogs are opened only by the app, and the app lives no longer than its window.
        Ok(unsafe { DisplayHandle::borrow_raw(self.1) })
    }
}

fn host(cc: &eframe::CreationContext) -> Host {
    let handles = cc.window_handle().ok().zip(cc.display_handle().ok());
    let parent = handles.map(|(window, display)| Parent(window.as_raw(), display.as_raw()));
    let dialog = move || {
        let dialog = rfd::FileDialog::new();
        if let Some(parent) = &parent { dialog.set_parent(parent) } else { dialog }
    };
    Host {
        pick_file: Box::new(move || dialog().pick_file()),
        pick_folder: Box::new(move || dialog().pick_folder()),
        save_file: Box::new(move |name| dialog().set_file_name(name).save_file()),
        clipboard: Box::new(|| arboard::Clipboard::new().ok()?.get_text().ok()),
    }
}

fn data_dir() -> Res<PathBuf> {
    if let Some(folder) = std::env::var_os("TRICURLATOPS_DATA_DIR") {
        return Ok(folder.into());
    }
    let base = std::env::var_os("APPDATA").ok_or("Windows did not say where app data goes.")?;
    Ok(Path::new(&base).join("TriCurlAtops"))
}

#[cfg(windows)]
fn focus_other_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow};
    let title: Vec<u16> = "TriCurlAtops\0".encode_utf16().collect();
    // SAFETY: the title ends with a zero, and the other calls accept any window handle.
    unsafe {
        let window = FindWindowW(std::ptr::null(), title.as_ptr());
        if !window.is_null() {
            if IsIconic(window) != 0 {
                ShowWindow(window, SW_RESTORE);
            }
            SetForegroundWindow(window);
        }
    }
}
#[cfg(not(windows))]
fn focus_other_window() {}

fn icon() -> IconData {
    let image = image::load_from_memory(include_bytes!("../build/icon.png")).expect("the icon is a PNG").into_rgba8();
    let (width, height) = image.dimensions();
    IconData { rgba: image.into_raw(), width, height }
}

fn run() -> Res<()> {
    let data = data_dir()?;
    fs::create_dir_all(&data).map_err(at(&data))?;
    // Two copies would overwrite each other's settings, so the second one only shows the first.
    let lock_file = data.join("tricurlatops.lock");
    let lock = File::create(&lock_file).map_err(at(&lock_file))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            focus_other_window();
            return Ok(());
        }
        Err(TryLockError::Error(error)) => return Err(at(&lock_file)(error)),
    }
    let service = Service::open(&data, Rc::new(|path| trash::delete(path).map_err(|e| e.to_string())))?;
    let viewport = ViewportBuilder::default()
        .with_title("TriCurlAtops")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([760.0, 480.0])
        .with_icon(icon());
    let options = NativeOptions { viewport, ..Default::default() };
    eframe::run_native("TriCurlAtops", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, service, host(cc))))))
        .map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let Err(error) = run() else { return ExitCode::SUCCESS };
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title("TriCurlAtops could not start").set_description(error).show();
    ExitCode::FAILURE
}
