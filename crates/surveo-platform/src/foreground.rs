//! Fenêtre au premier plan de la session : son titre et le processus qui
//! la porte (SPEC.md, CLASS-5 ; IMPL.md, 5.2), sans droits
//! d'administration.
//!
//! - Windows : `GetForegroundWindow`, dans la session de l'agent.
//! - X11 : la propriété `_NET_ACTIVE_WINDOW` de la fenêtre racine, que
//!   tiennent les gestionnaires de fenêtres courants.
//! - Wayland : le système ne fait pas connaître la fenêtre active à une
//!   application ; rien n'est rendu. Une session Wayland a souvent un
//!   serveur X (XWayland), mais il ne connaît que ses propres fenêtres :
//!   s'y fier ferait prendre une ancienne fenêtre X pour le premier plan.

/// Fenêtre au premier plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreground {
    pub title: String,
    /// Processus de la fenêtre, quand le système le dit.
    pub pid: Option<u32>,
}

/// Fenêtre au premier plan, si le système la fait connaître.
pub fn foreground() -> Option<Foreground> {
    imp::foreground()
}

/// Le système fait connaître la fenêtre au premier plan.
pub fn supported() -> bool {
    imp::supported()
}

#[cfg(target_os = "linux")]
mod imp {
    use super::Foreground;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ConnectionExt, Window};
    use x11rb::rust_connection::RustConnection;

    pub fn supported() -> bool {
        !crate::env_set("WAYLAND_DISPLAY") && crate::env_set("DISPLAY")
    }

    pub fn foreground() -> Option<Foreground> {
        if !supported() {
            return None;
        }
        match read() {
            Ok(f) => f,
            Err(e) => {
                log::debug!("fenêtre au premier plan illisible : {e:#}");
                None
            }
        }
    }

    fn atom(conn: &RustConnection, name: &str) -> anyhow::Result<Atom> {
        Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    fn read() -> anyhow::Result<Option<Foreground>> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let active = atom(&conn, "_NET_ACTIVE_WINDOW")?;
        let reply = conn.get_property(false, root, active, AtomEnum::WINDOW, 0, 1)?.reply()?;
        let Some(win) = reply.value32().and_then(|mut v| v.next()).filter(|w| *w != 0) else { return Ok(None) };
        let title = title(&conn, win)?;
        let wm_pid = atom(&conn, "_NET_WM_PID")?;
        let pid = conn.get_property(false, win, wm_pid, AtomEnum::CARDINAL, 0, 1)?.reply()?.value32().and_then(|mut v| v.next());
        Ok(Some(Foreground { title, pid }))
    }

    /// `_NET_WM_NAME` en UTF-8, sinon l'ancien `WM_NAME`.
    fn title(conn: &RustConnection, win: Window) -> anyhow::Result<String> {
        let (name, utf8) = (atom(conn, "_NET_WM_NAME")?, atom(conn, "UTF8_STRING")?);
        let r = conn.get_property(false, win, name, utf8, 0, 1024)?.reply()?;
        if !r.value.is_empty() {
            return Ok(String::from_utf8_lossy(&r.value).into_owned());
        }
        let r = conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 1024)?.reply()?;
        // Latin-1 : chaque octet est un caractère.
        Ok(r.value.iter().map(|&b| b as char).collect())
    }
}

#[cfg(windows)]
mod imp {
    use super::Foreground;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId};

    pub fn supported() -> bool {
        true
    }

    pub fn foreground() -> Option<Foreground> {
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let len = GetWindowTextLengthW(hwnd).max(0) as usize;
            let mut buf = vec![0u16; len + 1];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            Some(Foreground { title: String::from_utf16_lossy(&buf[..n]), pid: (pid != 0).then_some(pid) })
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::Foreground;

    pub fn supported() -> bool {
        false
    }

    pub fn foreground() -> Option<Foreground> {
        None
    }
}
