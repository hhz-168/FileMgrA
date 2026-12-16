use crate::error::{AppError, AppResult};
use tauri::WebviewWindow;

/// 呼叫 Windows Shell 對指定檔案／目錄的原生右鍵選單（與檔案總管相同）。
/// 同步命令在 Tauri 主執行緒執行，正好符合 TrackPopupMenu 的需求。
#[tauri::command]
pub fn show_windows_shell_menu(
    window: WebviewWindow,
    path: String,
    x: f64,
    y: f64,
) -> AppResult<()> {
    #[cfg(windows)]
    {
        windows_impl::show_menu(&window, &path, x, y)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, path, x, y);
        Err(AppError::new(
            "UNSUPPORTED",
            "Windows shell menu is only available on Windows",
        ))
    }
}

#[cfg(windows)]
mod windows_impl {
    use crate::error::{AppError, AppResult};
    use std::ffi::c_void;
    use std::mem::size_of;
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::ClientToScreen;
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        CMINVOKECOMMANDINFOEX, IContextMenu, IShellFolder, SHBindToParent, SHParseDisplayName,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreatePopupMenu, DestroyMenu, HMENU, PostMessageW, SW_SHOWNORMAL, SetForegroundWindow,
        TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_NULL,
    };
    use windows::core::{PCSTR, PCWSTR};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn show_menu(window: &WebviewWindow, path: &str, x: f64, y: f64) -> AppResult<()> {
        let hwnd = window
            .hwnd()
            .map_err(|err| AppError::new("SHELL_MENU_FAILED", err.to_string()))?;
        let hwnd = HWND(hwnd.0);

        unsafe {
            // Shell 選單要求 STA；若執行緒已初始化為其他模式，忽略錯誤沿用現狀。
            let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let result = show_menu_inner(hwnd, path, x, y);
            if com_initialized {
                CoUninitialize();
            }
            result
        }
    }

    unsafe fn show_menu_inner(hwnd: HWND, path: &str, x: f64, y: f64) -> AppResult<()> {
        unsafe {
            let wide_path = wide(path);
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            SHParseDisplayName(
                PCWSTR(wide_path.as_ptr()),
                None,
                &mut pidl,
                Default::default(),
                None,
            )
            .map_err(|err| AppError::new("SHELL_MENU_FAILED", err.message()))?;
            if pidl.is_null() {
                return Err(AppError::new("SHELL_MENU_FAILED", "invalid path"));
            }

            let mut child_pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            let folder: IShellFolder = match SHBindToParent(pidl, Some(&mut child_pidl)) {
                Ok(folder) => folder,
                Err(err) => {
                    CoTaskMemFree(Some(pidl as *const c_void));
                    return Err(AppError::new("SHELL_MENU_FAILED", err.message()));
                }
            };

            let build_result = (|| -> AppResult<()> {
                let context_menu: IContextMenu = folder
                    .GetUIObjectOf(hwnd, &[child_pidl as *const ITEMIDLIST], None)
                    .map_err(|err| AppError::new("SHELL_MENU_FAILED", err.message()))?;

                let menu: HMENU = CreatePopupMenu()
                    .map_err(|err| AppError::new("SHELL_MENU_FAILED", err.message()))?;

                let query_result = context_menu.QueryContextMenu(menu, 0, 1, 0x7FFF, 0);
                if query_result.is_err() {
                    let _ = DestroyMenu(menu);
                    return Err(AppError::new(
                        "SHELL_MENU_FAILED",
                        format!("QueryContextMenu failed: {query_result:?}"),
                    ));
                }

                let mut pt = POINT {
                    x: x.round() as i32,
                    y: y.round() as i32,
                };
                let _ = ClientToScreen(hwnd, &mut pt);

                let _ = SetForegroundWindow(hwnd);
                let cmd = TrackPopupMenuEx(
                    menu,
                    (TPM_RETURNCMD | TPM_RIGHTBUTTON).0,
                    pt.x,
                    pt.y,
                    hwnd,
                    None,
                );
                let _ = PostMessageW(Some(hwnd), WM_NULL, Default::default(), Default::default());
                let cmd_id = cmd.0;

                if cmd_id != 0 {
                    let info = CMINVOKECOMMANDINFOEX {
                        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                        fMask: 0,
                        hwnd,
                        lpVerb: PCSTR(cmd_id as usize as *const u8),
                        lpParameters: PCSTR::null(),
                        lpDirectory: PCSTR::null(),
                        nShow: SW_SHOWNORMAL.0 as i32,
                        dwHotKey: 0,
                        hIcon: Default::default(),
                        lpTitle: PCSTR::null(),
                        lpVerbW: PCWSTR::null(),
                        lpParametersW: PCWSTR::null(),
                        lpDirectoryW: PCWSTR::null(),
                        lpTitleW: PCWSTR::null(),
                        ptInvoke: pt,
                    };
                    let invoke_result = context_menu
                        .InvokeCommand(&info as *const CMINVOKECOMMANDINFOEX as *const _);
                    if let Err(err) = invoke_result {
                        let _ = DestroyMenu(menu);
                        return Err(AppError::new("SHELL_MENU_FAILED", err.message()));
                    }
                }
                let _ = DestroyMenu(menu);
                Ok(())
            })();

            CoTaskMemFree(Some(child_pidl as *const c_void));
            CoTaskMemFree(Some(pidl as *const c_void));
            build_result
        }
    }
}
