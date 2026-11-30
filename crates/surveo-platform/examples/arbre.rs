//! Diagnostic : applications, fenêtres et objets du bus d'accessibilité,
//! avec leur rôle et leur état (IMPL.md, 5.3).
use atspi::proxy::accessible::AccessibleProxy;
use atspi::zbus::proxy::CacheProperties;

fn main() {
    tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(run());
}

async fn run() {
    let conn = atspi::AccessibilityConnection::new().await.expect("bus");
    let root = conn.root_accessible_on_registry().await.unwrap();
    let n = root.child_count().await.unwrap();
    let mut apps = vec![];
    for i in 0..n { apps.push(root.get_child_at_index(i).await.unwrap()); }
    println!("{} application(s)", apps.len());
    let mut queue: std::collections::VecDeque<(atspi::ObjectRefOwned, usize)> = apps.into_iter().map(|a| (a, 0)).collect();
    let mut n = 0;
    while let Some((o, depth)) = queue.pop_front() {
        n += 1;
        if n > 400 { break }
        let (Some(name), path) = (o.name_as_str(), o.path_as_str()) else { continue };
        let Ok(p) = AccessibleProxy::builder(conn.connection()).destination(name).unwrap().path(path).unwrap().cache_properties(CacheProperties::No).build().await else { continue };
        let role = p.get_role().await.map(|r| format!("{r:?}")).unwrap_or_default();
        let state = p.get_state().await.map(|s| format!("{s:?}")).unwrap_or_default();
        let label = p.name().await.unwrap_or_default();
        println!("{}{name}{path} {role} « {label} » {state}", "  ".repeat(depth));
        if let Ok(ch) = p.get_children().await {
            for c in ch { queue.push_front((c, depth + 1)); }
        }
    }
}
