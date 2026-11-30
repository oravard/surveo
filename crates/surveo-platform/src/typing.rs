//! Texte du champ où l'utilisateur écrit, celui qui a le focus (SPEC.md,
//! SENS-8 ; IMPL.md, 5.3), lu comme le fait un lecteur d'écran : par les
//! interfaces d'accessibilité du système, sans hook clavier et sans droits
//! d'administration. Les touches frappées ne sont jamais vues, seulement le
//! texte du champ.
//!
//! - Windows : UI Automation, l'élément qui a le focus clavier
//!   (`GetFocusedElement`), s'il est modifiable.
//! - Linux : AT-SPI, sur le bus d'accessibilité de la session, Wayland
//!   compris. Le bus ne dit pas quel objet a le focus : on suit pour cela
//!   les changements d'état « focused », et l'on cherche dans la fenêtre
//!   active l'objet qui l'avait déjà avant le début de l'écoute, ou quand
//!   celui qu'on suivait l'a perdu. Les applications Qt, Chromium et
//!   Firefox n'exposent leur accessibilité que si une aide technique la
//!   demande (`org.a11y.Status.IsEnabled`), et seulement à leur lancement
//!   pour Firefox : le réglage est posé dès que l'analyse peut avoir lieu
//!   sur le poste ([`enable_accessibility`]), puis rétabli, même après un
//!   arrêt brutal ([`restore_leftover`]).
//!
//! Ne sont jamais lus : un champ de mot de passe, un champ en lecture seule
//! (une page web, un document ouvert pour lecture), les fenêtres de ce
//! programme.

use std::path::Path;

/// Au-delà, seul le paragraphe où se trouve le curseur est lu.
pub const MAX_CHARS: usize = 4000;

/// Champ qui a le focus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Désigne ce champ tant qu'il garde le focus : un autre champ en a
    /// une autre.
    pub key: String,
    /// Son texte, ou le paragraphe du curseur s'il est long.
    pub text: String,
}

/// Lecture du champ qui a le focus, tant que l'objet vit.
pub struct Typing(imp::Reader);

impl Typing {
    /// Prépare la lecture. `marker` note, sous Linux, un réglage
    /// d'accessibilité à rétablir.
    pub fn start(marker: &Path) -> Result<Self, String> {
        imp::start(marker).map(Self)
    }

    /// Champ modifiable qui a le focus, s'il y en a un.
    pub fn focused(&self) -> Option<Field> {
        self.0.focused()
    }
}

/// Demande aux applications d'exposer leur accessibilité, y compris à
/// celles qui se lanceront ensuite (Linux) ; `marker` note qu'il faudra
/// rétablir le réglage. Sans effet s'il est déjà posé.
pub fn enable_accessibility(marker: &Path) -> Result<(), String> {
    imp::enable_accessibility(marker)
}

/// Rétablit le réglage d'accessibilité posé par [`enable_accessibility`],
/// ou laissé par un arrêt brutal (Linux).
pub fn restore_leftover(marker: &Path) {
    imp::restore_leftover(marker)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{Field, MAX_CHARS};
    use atspi::connection::{read_session_accessibility, set_session_accessibility};
    use atspi::events::object::StateChangedEvent;
    use atspi::events::{Event, ObjectEvents};
    use atspi::proxy::accessible::AccessibleProxy;
    use atspi::proxy::text::TextProxy;
    use atspi::zbus::proxy::CacheProperties;
    use atspi::{AccessibilityConnection, Granularity, Role, State};
    use futures_util::StreamExt;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// Délai d'une lecture : une application figée ne bloque pas l'analyse.
    const READ_TIMEOUT: Duration = Duration::from_millis(800);
    /// Recherche du focus dans la fenêtre active : au plus ce délai, ce
    /// nombre d'objets, et une fois par [`SEARCH_EVERY`].
    const SEARCH_TIMEOUT: Duration = Duration::from_millis(1500);
    const SEARCH_MAX: usize = 1500;
    const SEARCH_EVERY: Duration = Duration::from_secs(10);
    /// Racine de chaque application sur le bus d'accessibilité.
    const APP_ROOT: &str = "/org/a11y/atspi/accessible/root";

    pub struct Reader {
        rt: tokio::runtime::Runtime,
        conn: AccessibilityConnection,
        /// Dernier objet qui a pris le focus : nom sur le bus, chemin.
        focus: Arc<Mutex<Option<(String, String)>>>,
        /// Le réglage `IsEnabled` a été posé ici, et ce fichier le note.
        restore: Option<PathBuf>,
        /// Dernière recherche du focus dans la fenêtre active.
        searched: Mutex<Option<std::time::Instant>>,
    }

    pub fn start(marker: &Path) -> Result<Reader, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("accessibilite")
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let focus = Arc::new(Mutex::new(None));
        let (conn, restore) = rt.block_on(async {
            let before = read_session_accessibility().await.map_err(|e| format!("bus d'accessibilité introuvable ({e})"))?;
            let mut restore = None;
            if !before {
                // Noté avant d'être posé : rétabli même si l'agent s'arrête
                // brutalement.
                std::fs::write(marker, b"IsEnabled\n").map_err(|e| e.to_string())?;
                set_session_accessibility(true).await.map_err(|e| format!("accessibilité impossible à demander ({e})"))?;
                restore = Some(marker.to_path_buf());
            }
            let joined = async {
                let conn = AccessibilityConnection::new().await.map_err(|e| format!("bus d'accessibilité injoignable ({e})"))?;
                conn.register_event::<StateChangedEvent>().await.map_err(|e| e.to_string())?;
                Ok::<_, String>(conn)
            };
            match joined.await {
                Ok(conn) => Ok((conn, restore)),
                // Le réglage posé est rétabli aussitôt.
                Err(e) => {
                    if restore.is_some() && set_session_accessibility(false).await.is_ok() {
                        let _ = std::fs::remove_file(marker);
                    }
                    Err(e)
                }
            }
        })?;
        let (c, f) = (conn.clone(), focus.clone());
        rt.spawn(async move {
            let events = c.event_stream();
            futures_util::pin_mut!(events);
            while let Some(ev) = events.next().await {
                if let Ok(Event::Object(ObjectEvents::StateChanged(e))) = ev {
                    if e.state == State::Focused && e.enabled {
                        if let Some(name) = e.item.name_as_str() {
                            *f.lock().unwrap() = Some((name.to_string(), e.item.path_as_str().to_string()));
                        }
                    }
                }
            }
        });
        Ok(Reader { rt, conn, focus, restore, searched: Mutex::new(None) })
    }

    impl Reader {
        pub fn focused(&self) -> Option<Field> {
            let known = self.focus.lock().unwrap().clone();
            if let Some((name, path)) = &known {
                match self.rt.block_on(async { tokio::time::timeout(READ_TIMEOUT, self.read(name, path)).await }) {
                    Ok(Ok(Read::Field(f))) => return Some(f),
                    Ok(Ok(Read::Other)) => return None,
                    Ok(Ok(Read::Lost)) => {}
                    Ok(Err(e)) => log::debug!("champ {name}{path} illisible : {e}"),
                    Err(_) => return None,
                }
            }
            // Focus inconnu ou perdu : on le cherche, mais pas à chaque fois.
            {
                let mut s = self.searched.lock().unwrap();
                if s.is_some_and(|t| t.elapsed() < SEARCH_EVERY) {
                    return None;
                }
                *s = Some(std::time::Instant::now());
            }
            let found = self.rt.block_on(async { tokio::time::timeout(SEARCH_TIMEOUT, self.search()).await });
            let (name, path) = match found {
                Ok(Ok(Some(f))) => f,
                Ok(Err(e)) => {
                    log::debug!("focus introuvable : {e}");
                    return None;
                }
                _ => return None,
            };
            *self.focus.lock().unwrap() = Some((name.clone(), path.clone()));
            match self.rt.block_on(async { tokio::time::timeout(READ_TIMEOUT, self.read(&name, &path)).await }) {
                Ok(Ok(Read::Field(f))) => Some(f),
                _ => None,
            }
        }

        fn proxy<'a>(&'a self, name: &'a str, path: &'a str) -> impl std::future::Future<Output = atspi::zbus::Result<AccessibleProxy<'a>>> + 'a {
            async move { AccessibleProxy::builder(self.conn.connection()).destination(name)?.path(path)?.cache_properties(CacheProperties::No).build().await }
        }

        /// Objet qui a le focus dans la fenêtre active d'une application.
        /// Les applications sont prises sur le bus lui-même, et non dans le
        /// registre, où toutes ne s'inscrivent pas : chacune y publie sa
        /// racine au même chemin.
        async fn search(&self) -> atspi::zbus::Result<Option<(String, String)>> {
            let conn = self.conn.connection();
            let me = conn.unique_name().map(|n| n.to_string());
            let names = atspi::zbus::fdo::DBusProxy::new(conn).await?.list_names().await?;
            let mut seen = 0;
            for app in names.iter().map(|n| n.to_string()).filter(|n| n.starts_with(':') && Some(n) != me.as_ref()) {
                let app_name = app;
                let Ok(a) = self.proxy(&app_name, APP_ROOT).await else { continue };
                let Ok(windows) = children(&a).await else { continue };
                for w in windows {
                    let wp = w.path_as_str().to_string();
                    let Ok(win) = self.proxy(&app_name, &wp).await else { continue };
                    if !win.get_state().await.is_ok_and(|s| s.contains(State::Active)) {
                        continue;
                    }
                    let mut queue = std::collections::VecDeque::from([wp]);
                    while let Some(path) = queue.pop_front() {
                        seen += 1;
                        if seen > SEARCH_MAX {
                            return Ok(None);
                        }
                        let Ok(o) = self.proxy(&app_name, &path).await else { continue };
                        let Ok(state) = o.get_state().await else { continue };
                        if state.contains(State::Focused) {
                            return Ok(Some((app_name, path)));
                        }
                        // Ce qui n'est pas affiché n'a pas le focus.
                        if state.contains(State::Showing) || path == w.path_as_str() {
                            if let Ok(children) = children(&o).await {
                                queue.extend(children.iter().filter(|c| c.name_as_str() == Some(app_name.as_str())).map(|c| c.path_as_str().to_string()));
                            }
                        }
                    }
                }
            }
            Ok(None)
        }

        async fn read(&self, name: &str, path: &str) -> atspi::zbus::Result<Read> {
            let conn = self.conn.connection();
            let acc = self.proxy(name, path).await?;
            let state = acc.get_state().await?;
            if !state.contains(State::Focused) {
                return Ok(Read::Lost);
            }
            if !state.contains(State::Editable) || acc.get_role().await? == Role::PasswordText {
                return Ok(Read::Other);
            }
            let dbus = atspi::zbus::fdo::DBusProxy::new(conn).await?;
            let pid = dbus.get_connection_unix_process_id(atspi::zbus::names::BusName::try_from(name)?).await?;
            if pid == std::process::id() {
                return Ok(Read::Other);
            }
            let text = TextProxy::builder(conn).destination(name)?.path(path)?.cache_properties(CacheProperties::No).build().await?;
            let n = text.character_count().await?;
            let s = if n as usize <= MAX_CHARS {
                text.get_text(0, n).await?
            } else {
                let caret = text.caret_offset().await?;
                text.get_string_at_offset(caret, Granularity::Paragraph).await?.0
            };
            Ok(Read::Field(Field { key: format!("{pid}:{name}{path}"), text: s }))
        }
    }

    /// Enfants d'un objet. Le registre ne connaît pas `GetChildren` : ses
    /// applications se lisent une à une.
    async fn children(o: &AccessibleProxy<'_>) -> atspi::zbus::Result<Vec<atspi::ObjectRefOwned>> {
        if let Ok(c) = o.get_children().await {
            if !c.is_empty() {
                return Ok(c);
            }
        }
        let n = o.child_count().await?;
        let mut out = Vec::with_capacity(n.max(0) as usize);
        for i in 0..n {
            out.push(o.get_child_at_index(i).await?);
        }
        Ok(out)
    }

    /// Ce que dit l'objet suivi.
    enum Read {
        Field(Field),
        /// Il a le focus, mais ce n'est pas un champ à lire.
        Other,
        /// Il n'a plus le focus.
        Lost,
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            if let Some(marker) = &self.restore {
                if let Err(e) = self.rt.block_on(set_session_accessibility(false)) {
                    log::warn!("réglage d'accessibilité impossible à rétablir : {e}");
                } else {
                    let _ = std::fs::remove_file(marker);
                }
            }
        }
    }

    pub fn enable_accessibility(marker: &Path) -> Result<(), String> {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        rt.block_on(async {
            let before = read_session_accessibility().await.map_err(|e| format!("bus d'accessibilité introuvable ({e})"))?;
            if !before {
                std::fs::write(marker, b"IsEnabled\n").map_err(|e| e.to_string())?;
                set_session_accessibility(true).await.map_err(|e| format!("accessibilité impossible à demander ({e})"))?;
                log::info!("accessibilité demandée aux applications de la session");
            }
            Ok(())
        })
    }

    pub fn restore_leftover(marker: &Path) {
        if !marker.exists() {
            return;
        }
        let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
        match rt.block_on(set_session_accessibility(false)) {
            Ok(()) => {
                log::info!("réglage d'accessibilité de la session rétabli");
                let _ = std::fs::remove_file(marker);
            }
            Err(e) => log::warn!("réglage d'accessibilité impossible à rétablir : {e}"),
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{Field, MAX_CHARS};
    use std::path::Path;
    use std::sync::mpsc;
    use std::time::Duration;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::*;

    type Reply = mpsc::Sender<Option<Field>>;

    /// UI Automation sur un fil à lui : ses objets restent dans
    /// l'appartement COM qui les a créés.
    pub struct Reader {
        tx: mpsc::Sender<Reply>,
    }

    pub fn start(_marker: &Path) -> Result<Reader, String> {
        let (tx, rx) = mpsc::channel::<Reply>();
        let (ready_tx, ready_rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("ui-automation".into())
            .spawn(move || {
                let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let uia: windows::core::Result<IUIAutomation> = unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) };
                match uia {
                    Ok(uia) => {
                        let _ = ready_tx.send(Ok(()));
                        let mut last: Option<IUIAutomationElement> = None;
                        let mut field = 0u64;
                        for reply in rx {
                            let _ = reply.send(read(&uia, &mut last, &mut field));
                        }
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!("UI Automation indisponible ({e})")));
                    }
                }
                unsafe { CoUninitialize() };
            })
            .map_err(|e| e.to_string())?;
        ready_rx.recv().map_err(|e| e.to_string())??;
        Ok(Reader { tx })
    }

    pub fn enable_accessibility(_marker: &Path) -> Result<(), String> {
        Ok(())
    }

    impl Reader {
        pub fn focused(&self) -> Option<Field> {
            let (t, r) = mpsc::channel();
            self.tx.send(t).ok()?;
            r.recv_timeout(Duration::from_secs(2)).ok().flatten()
        }
    }

    /// Le champ qui a le focus, s'il est modifiable. `last` et `field`
    /// donnent à chaque champ sa clé : la même tant que le focus y reste.
    fn read(uia: &IUIAutomation, last: &mut Option<IUIAutomationElement>, field: &mut u64) -> Option<Field> {
        unsafe {
            let el = uia.GetFocusedElement().ok()?;
            let pid = el.CurrentProcessId().ok()? as u32;
            if pid == std::process::id() || el.CurrentIsPassword().ok()?.as_bool() {
                return None;
            }
            let ctype = el.CurrentControlType().ok()?;
            let value = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok();
            let text = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok();
            // Une page web ou un document en lecture seule ne sont pas ce
            // que l'élève écrit.
            let editable = match &value {
                Some(v) => !v.CurrentIsReadOnly().ok()?.as_bool(),
                None => ctype == UIA_EditControlTypeId || (ctype == UIA_DocumentControlTypeId && el.GetCurrentPattern(UIA_TextEditPatternId).is_ok()),
            };
            if !editable {
                return None;
            }
            let s = match (&text, &value) {
                (Some(t), _) => {
                    let all = t.DocumentRange().ok()?.GetText(MAX_CHARS as i32 + 1).ok()?.to_string();
                    if all.chars().count() <= MAX_CHARS {
                        all
                    } else {
                        let range = t.GetSelection().ok()?.GetElement(0).ok()?;
                        range.ExpandToEnclosingUnit(TextUnit_Paragraph).ok()?;
                        range.GetText(MAX_CHARS as i32).ok()?.to_string()
                    }
                }
                (None, Some(v)) => v.CurrentValue().ok()?.to_string(),
                (None, None) => return None,
            };
            let same = last.as_ref().is_some_and(|l| uia.CompareElements(l, &el).is_ok_and(|b| b.as_bool()));
            if !same {
                *field += 1;
                *last = Some(el);
            }
            Some(Field { key: format!("{pid}:{field}"), text: s })
        }
    }

    pub fn restore_leftover(_marker: &Path) {}
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::Field;
    use std::path::Path;

    pub struct Reader;

    pub fn start(_marker: &Path) -> Result<Reader, String> {
        Err("lecture du texte non prise en charge sur ce système".into())
    }

    impl Reader {
        pub fn focused(&self) -> Option<Field> {
            None
        }
    }

    pub fn enable_accessibility(_marker: &Path) -> Result<(), String> {
        Ok(())
    }

    pub fn restore_leftover(_marker: &Path) {}
}
