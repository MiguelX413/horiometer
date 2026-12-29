//! Finds a running copy of the program, and the tray, over D-Bus.

// The code that `interface` generates uses every parameter.
#![expect(clippy::used_underscore_binding)]

use std::collections::HashMap;

use tokio::sync::mpsc::UnboundedSender;
use zbus::{Connection, OwnedVariant, Proxy, connection, interface};

use crate::Action;

const NAME: &str = "io.github.MiguelX413.horiometer";
const PATH: &str = "/io/github/MiguelX413/horiometer";

/// Receives requests from later copies of the program.
struct Application(UnboundedSender<Action>);

#[interface(name = "org.freedesktop.Application")]
impl Application {
    fn activate(&self, _platform_data: HashMap<String, OwnedVariant>) {
        // This fails only while the program exits.
        let _ = self.0.send(Action::Open);
    }
}

/// The program's place in the user's desktop session.
pub struct Session(Connection);

impl Session {
    /// Joins the session, or returns `None` if another copy is running.
    pub async fn join(actions: UnboundedSender<Action>) -> zbus::Result<Option<Self>> {
        let connection = connection::Builder::session()
            .serve_at(PATH, Application(actions))
            .name(NAME)
            // By default, a later copy would take the name instead of failing.
            .allow_name_replacements(false)
            .build()
            .await;
        match connection {
            Ok(connection) => Ok(Some(Self(connection))),
            Err(zbus::Error::NameTaken) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Asks the running copy to open its window.
    pub async fn open_running() -> zbus::Result<()> {
        let connection = Connection::session().await?;
        let application =
            Proxy::new(&connection, NAME, PATH, "org.freedesktop.Application").await?;
        let platform_data = HashMap::<&str, OwnedVariant>::new();
        application.call("Activate", &(platform_data,)).await
    }

    /// Whether the desktop shows tray icons.
    pub async fn has_tray(&self) -> bool {
        let shown = async {
            Proxy::new(
                &self.0,
                "org.kde.StatusNotifierWatcher",
                "/StatusNotifierWatcher",
                "org.kde.StatusNotifierWatcher",
            )
            .await?
            .get_property("IsStatusNotifierHostRegistered")
            .await
        };
        shown.await.unwrap_or(false)
    }
}
