// The number of arguments is defined by the Freedesktop Notifications D-Bus protocol.
// Do not refactor these parameters into a struct.
#![allow(clippy::too_many_arguments)]

use std::collections::HashMap;

use zbus::OwnedVariant;
use zbus::proxy;

#[proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications"
)]
trait Notifications {
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: &[&str],
        hints: HashMap<&str, OwnedVariant>,
        expire_timeout: i32,
    ) -> zbus::Result<u32>;
}

pub async fn notify(summary: &str, body: &str) -> zbus::Result<u32> {
    let connection = zbus::Connection::session().await?;
    let proxy = NotificationsProxy::new(&connection).await?;

    proxy
        .notify(
            "Mimi IME",
            0,
            "mimi-ime",
            summary,
            body,
            &[],
            HashMap::new(),
            1500,
        )
        .await
}
