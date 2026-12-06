// SPDX-License-Identifier: GPL-3.0-or-later
//
//! The saved connection library, kept in the same XDG data directory the
//! existing Linux client uses for its extra libraries:
//! `$XDG_DATA_HOME/vento/connections.json` (or `~/.local/share/vento`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::{Connection, Protocol};

/// The connection library: saved machines plus the groups that have no
/// members yet. Both live in the same file so export and import round-trip
/// empty groups too.
#[derive(Clone, Debug, Default)]
pub struct Library {
    pub groups: Vec<String>,
    pub connections: Vec<Connection>,
}

#[derive(Serialize, Deserialize)]
struct StoreFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    groups: Vec<String>,
    #[serde(default)]
    connections: Vec<StoredConnection>,
}

#[derive(Serialize, Deserialize)]
struct StoredConnection {
    name: String,
    host: String,
    port: u16,
    protocol: Protocol,
    #[serde(default)]
    username: String,
    #[serde(default = "yes")]
    send_clipboard: bool,
    #[serde(default = "yes")]
    receive_clipboard: bool,
    #[serde(default = "yes")]
    grab_keyboard: bool,
    #[serde(default = "yes")]
    save_password: bool,
    #[serde(default)]
    admin: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
}

fn yes() -> bool {
    true
}

impl From<&Connection> for StoredConnection {
    fn from(c: &Connection) -> Self {
        Self {
            name: c.name.clone(),
            host: c.host.clone(),
            port: c.port,
            protocol: c.protocol,
            username: c.username.clone(),
            send_clipboard: c.send_clipboard,
            receive_clipboard: c.receive_clipboard,
            grab_keyboard: c.grab_keyboard,
            save_password: c.save_password,
            admin: c.admin,
            pinned: c.pinned,
            group: c.group.clone(),
        }
    }
}

impl From<StoredConnection> for Connection {
    fn from(c: StoredConnection) -> Self {
        Self {
            name: c.name,
            host: c.host,
            port: c.port,
            protocol: c.protocol,
            username: c.username,
            last_used: String::new(),
            online: false,
            send_clipboard: c.send_clipboard,
            receive_clipboard: c.receive_clipboard,
            grab_keyboard: c.grab_keyboard,
            save_password: c.save_password,
            admin: c.admin,
            pinned: c.pinned,
            group: c.group.filter(|group| !group.trim().is_empty()),
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".local/share")
        });
    base.join("vento")
}

pub fn path() -> PathBuf {
    data_dir().join("connections.json")
}

/// The session state directory, matching the existing Linux client's
/// `$XDG_STATE_HOME/vento` default.
pub fn state_dir() -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".local/state")
        });
    base.join("vento")
}

fn encode(library: &Library) -> io::Result<Vec<u8>> {
    let store = StoreFile {
        version: 2,
        groups: library.groups.clone(),
        connections: library
            .connections
            .iter()
            .map(StoredConnection::from)
            .collect(),
    };
    serde_json::to_vec_pretty(&store).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn decode(data: &[u8]) -> io::Result<Library> {
    let store: StoreFile =
        serde_json::from_slice(data).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Library {
        groups: store.groups,
        connections: store
            .connections
            .into_iter()
            .map(Connection::from)
            .collect(),
    })
}

pub fn load() -> io::Result<Library> {
    let path = path();
    let data = match fs::read(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Library::default()),
        Err(e) => return Err(e),
    };
    decode(&data)
}

pub fn save(library: &Library) -> io::Result<()> {
    let dir = data_dir();
    fs::create_dir_all(&dir)?;
    let data = encode(library)?;
    let path = path();
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data)?;
    fs::rename(&tmp, &path)?;
    Ok(())
}

/// Where the save dialog starts.
pub fn export_dir() -> PathBuf {
    data_dir().join("exports")
}

/// The default filename offered by the save dialog.
pub fn suggested_export_name() -> String {
    format!("connections-{}.json", timestamp())
}

/// Write the connection library to the chosen path.
pub fn export_to(path: &Path, library: &Library) -> io::Result<()> {
    fs::write(path, encode(library)?)
}

/// Read a connections file written by `export_to`.
pub fn import(path: &Path) -> io::Result<Library> {
    let data = fs::read(path)?;
    decode(&data)
}

/// A local-time stamp for export filenames. `date` is part of coreutils on
/// every Linux system this app targets; the epoch is the fallback.
fn timestamp() -> String {
    std::process::Command::new("date")
        .arg("+%Y%m%d-%H%M%S")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs().to_string())
                .unwrap_or_else(|_| "unknown".to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Protocol;

    fn connection(protocol: Protocol) -> Connection {
        Connection {
            name: "Machine".into(),
            host: "192.0.2.10".into(),
            port: protocol.default_port(),
            protocol,
            username: "user".into(),
            last_used: "yesterday".into(),
            online: false,
            send_clipboard: true,
            receive_clipboard: true,
            grab_keyboard: true,
            save_password: true,
            admin: false,
            pinned: false,
            group: None,
        }
    }

    #[test]
    fn every_backend_survives_a_round_trip() {
        let connections = vec![
            connection(Protocol::VncTigerVnc),
            connection(Protocol::VncLibVnc),
            connection(Protocol::VncRust),
            connection(Protocol::RdpFreeRdp),
            connection(Protocol::RdpIronRdp),
            connection(Protocol::Spice),
            connection(Protocol::RustDesk),
        ];
        let library = Library {
            groups: vec!["Home".into(), "Work".into()],
            connections,
        };
        let decoded = decode(&encode(&library).unwrap()).unwrap();
        assert_eq!(decoded.groups, library.groups);
        assert_eq!(decoded.connections.len(), library.connections.len());
        for (a, b) in library.connections.iter().zip(decoded.connections.iter()) {
            assert_eq!(a.protocol, b.protocol);
            assert_eq!(a.name, b.name);
            assert_eq!(a.host, b.host);
            assert_eq!(a.port, b.port);
            assert_eq!(a.username, b.username);
        }
    }

    #[test]
    fn the_old_vnc_name_still_loads_as_the_rust_client() {
        let data = br#"{"version":1,"connections":[
            {"name":"Old","host":"example.test","port":5900,"protocol":"vnc","username":""}
        ]}"#;
        let decoded = decode(data).unwrap();
        assert_eq!(decoded.connections.len(), 1);
        assert_eq!(decoded.connections[0].protocol, Protocol::VncRust);
        assert!(decoded.groups.is_empty());
    }

    #[test]
    fn admin_survives_and_an_old_record_defaults_to_off() {
        let mut connection = connection(Protocol::RdpFreeRdp);
        connection.admin = true;
        let library = Library {
            groups: Vec::new(),
            connections: vec![connection],
        };
        let decoded = decode(&encode(&library).unwrap()).unwrap();
        assert!(decoded.connections[0].admin);

        let old = br#"{"version":1,"connections":[
            {"name":"Old","host":"example.test","port":3389,"protocol":"rdp","username":"user"}
        ]}"#;
        assert!(!decode(old).unwrap().connections[0].admin);
    }

    #[test]
    fn pinned_survives_and_an_old_record_defaults_to_off() {
        let mut connection = connection(Protocol::VncTigerVnc);
        connection.pinned = true;
        let library = Library {
            groups: Vec::new(),
            connections: vec![connection],
        };
        let decoded = decode(&encode(&library).unwrap()).unwrap();
        assert!(decoded.connections[0].pinned);

        let old = br#"{"version":1,"connections":[
            {"name":"Old","host":"example.test","port":5900,"protocol":"tigervnc","username":""}
        ]}"#;
        assert!(!decode(old).unwrap().connections[0].pinned);
    }

    #[test]
    fn groups_survive_and_an_old_record_defaults_to_ungrouped() {
        let mut connection = connection(Protocol::VncTigerVnc);
        connection.group = Some("Guangzhou".into());
        let library = Library {
            groups: vec!["Guangzhou".into(), "Shenzhen".into()],
            connections: vec![connection],
        };
        let decoded = decode(&encode(&library).unwrap()).unwrap();
        assert_eq!(decoded.groups, vec!["Guangzhou", "Shenzhen"]);
        assert_eq!(decoded.connections[0].group.as_deref(), Some("Guangzhou"));

        let old = br#"{"version":1,"connections":[
            {"name":"Old","host":"example.test","port":5900,"protocol":"tigervnc","username":""}
        ]}"#;
        assert!(decode(old).unwrap().connections[0].group.is_none());
    }

    #[test]
    fn import_reads_an_exported_file() {
        let dir = std::env::temp_dir().join(format!("ventox-import-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("connections.json");
        let mut connection = connection(Protocol::VncTigerVnc);
        connection.pinned = true;
        connection.group = Some("Home".into());
        let library = Library {
            groups: vec!["Home".into(), "Empty".into()],
            connections: vec![connection],
        };
        export_to(&path, &library).unwrap();

        let imported = import(&path).unwrap();
        assert_eq!(imported.connections.len(), 1);
        assert!(imported.connections[0].pinned);
        assert_eq!(imported.connections[0].group.as_deref(), Some("Home"));
        assert_eq!(imported.connections[0].protocol, Protocol::VncTigerVnc);
        assert_eq!(imported.groups, library.groups);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_broken_file_is_an_error_not_an_empty_library() {
        assert!(decode(b"not json").is_err());
    }
}
