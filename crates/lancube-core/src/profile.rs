use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{BEDROCK_PORT, NETHERNET_PORT, Target};

/// Current on-disk profile schema version.
pub const PROFILE_VERSION: u32 = 1;
/// Default inclusive secondary RakNet port range.
pub const DEFAULT_PORT_RANGE: [u16; 2] = [49000, 65535];
/// Default adapter key meaning all interfaces.
pub const DEFAULT_ADAPTER_KEY: &str = "default";
/// Default adapter IPv4 address meaning all interfaces.
pub const DEFAULT_ADAPTER_IPV4: Ipv4Addr = Ipv4Addr::UNSPECIFIED;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A saved server row. The active selection lives on [`Profile`], not on rows.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SavedServer {
    pub name: String,
    pub address: String,
}

/// Persisted candidate application state.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    /// Server order, including duplicate entries.
    pub servers: Vec<SavedServer>,
    /// Index into `servers`, or `None` when no server is active.
    pub active_server_index: Option<usize>,
    /// Selected network interface key.
    pub adapter_key: String,
    /// Selected network interface IPv4 address.
    pub adapter_ipv4: Ipv4Addr,
    /// Inclusive local secondary RakNet port range.
    pub local_port_range: [u16; 2],
    /// Whether the legacy RakNet listener is enabled.
    pub legacy_raknet: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            servers: Vec::new(),
            active_server_index: None,
            adapter_key: DEFAULT_ADAPTER_KEY.to_owned(),
            adapter_ipv4: DEFAULT_ADAPTER_IPV4,
            local_port_range: DEFAULT_PORT_RANGE,
            legacy_raknet: true,
        }
    }
}

impl Profile {
    /// Validate invariants required before persisting or activating a profile.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.active_server_index
                .is_none_or(|index| index < self.servers.len()),
            "Active server index is outside the server list"
        );
        ensure!(!self.adapter_key.is_empty(), "Adapter key is empty");
        validate_port_range(self.local_port_range)?;
        for (index, server) in self.servers.iter().enumerate() {
            server
                .address
                .parse::<Target>()
                .with_context(|| format!("Server {} has an invalid address", index + 1))?;
        }
        Ok(())
    }
}

/// Whether a port range matches the renderer/helper contract.
pub fn valid_port_range([low, high]: [u16; 2]) -> bool {
    low <= high && !(low == high && (low == BEDROCK_PORT || low == NETHERNET_PORT))
}

fn validate_port_range(range: [u16; 2]) -> Result<()> {
    ensure!(valid_port_range(range), "Invalid local port range");
    Ok(())
}

#[derive(Serialize)]
struct StoredState<'a> {
    version: u32,
    #[serde(flatten)]
    profile: &'a Profile,
}

/// Exclusive owner of one candidate profile file.
pub struct Store {
    path: PathBuf,
    _lock: File,
    profile: Profile,
    diagnostics: Vec<String>,
}

impl Store {
    /// Open or create a versioned profile.
    ///
    /// A new profile file is created atomically from defaults or, when
    /// `import_path` is explicitly supplied, from that file. The import source
    /// is only read, never edited. A malformed existing new profile is an
    /// error and is not replaced from `import_path`.
    pub fn open(path: impl AsRef<Path>, import_path: Option<&Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            fs::create_dir_all(parent).with_context(|| {
                format!("Could not create profile directory {}", parent.display())
            })?;
        }
        let lock_path = lock_path_for(&path);
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .with_context(|| format!("Could not open profile lock {}", lock_path.display()))?;
        lock.try_lock().with_context(|| {
            format!(
                "Profile {} is already open in another instance",
                path.display()
            )
        })?;

        match fs::read_to_string(&path) {
            Ok(text) => {
                let profile = parse_stored_profile(&text)
                    .with_context(|| format!("Could not load profile {}", path.display()))?;
                Ok(Self {
                    path,
                    _lock: lock,
                    profile,
                    diagnostics: Vec::new(),
                })
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let mut diagnostics = Vec::new();
                let profile = match import_path {
                    Some(source) => match fs::read_to_string(source) {
                        Ok(text) => import_profile(&text, &mut diagnostics).with_context(|| {
                            format!("Could not import profile {}", source.display())
                        })?,
                        Err(error) if error.kind() == io::ErrorKind::NotFound => Profile::default(),
                        Err(error) => {
                            return Err(anyhow::Error::new(error)).with_context(|| {
                                format!("Could not read import profile {}", source.display())
                            });
                        }
                    },
                    None => Profile::default(),
                };
                profile.validate().context("Imported profile is invalid")?;
                write_atomic(&path, &profile)?;
                Ok(Self {
                    path,
                    _lock: lock,
                    profile,
                    diagnostics,
                })
            }
            Err(error) => Err(anyhow::Error::new(error))
                .with_context(|| format!("Could not read profile {}", path.display())),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Diagnostics collected while importing or repairing defaults.
    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    /// Validate and atomically persist a replacement profile before exposing it
    /// as the current state.
    pub fn replace(&mut self, profile: Profile) -> Result<()> {
        profile
            .validate()
            .context("Refusing to persist invalid profile")?;
        write_atomic(&self.path, &profile)?;
        self.profile = profile;
        Ok(())
    }

    /// Alias for [`Store::replace`].
    pub fn save(&mut self, profile: Profile) -> Result<()> {
        self.replace(profile)
    }
}

fn lock_path_for(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".lock");
    PathBuf::from(name)
}

fn parse_stored_profile(text: &str) -> Result<Profile> {
    let value: Value = serde_json::from_str(text).context("Malformed profile state JSON")?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .context("Profile state is missing a numeric version")?;
    ensure!(
        version == u64::from(PROFILE_VERSION),
        "Unsupported profile state version {version} (expected {PROFILE_VERSION})"
    );
    let profile: Profile =
        serde_json::from_value(value).context("Malformed profile state fields")?;
    profile.validate().context("Invalid profile state")?;
    Ok(profile)
}

fn write_atomic(path: &Path, profile: &Profile) -> Result<()> {
    let stored = StoredState {
        version: PROFILE_VERSION,
        profile,
    };
    let bytes = serde_json::to_vec(&stored).context("Could not serialize profile state")?;
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty());
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Profile path must have a file name")?;
    let parent = parent.unwrap_or_else(|| Path::new("."));

    let mut last_error = None;
    for _ in 0..64 {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let count = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(
            ".{file_name}.tmp-{}-{count}-{nonce}",
            std::process::id()
        ));
        let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                last_error = Some(error);
                continue;
            }
            Err(error) => {
                return Err(anyhow::Error::new(error)).with_context(|| {
                    format!("Could not create temporary profile {}", temp.display())
                });
            }
        };

        let result = (|| -> io::Result<()> {
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, path)?;
            #[cfg(unix)]
            if let Ok(directory) = File::open(parent) {
                let _ = directory.sync_all();
            }
            Ok(())
        })();
        if let Err(error) = result {
            let _ = fs::remove_file(&temp);
            return Err(anyhow::Error::new(error))
                .with_context(|| format!("Could not replace profile {}", path.display()));
        }
        return Ok(());
    }
    Err(last_error
        .map(anyhow::Error::new)
        .unwrap_or_else(|| anyhow::anyhow!("Could not allocate temporary profile file")))
    .with_context(|| format!("Could not replace profile {}", path.display()))
}

fn import_profile(text: &str, diagnostics: &mut Vec<String>) -> Result<Profile> {
    let value: Value = serde_json::from_str(text).context("Malformed JSON")?;
    let object = value
        .as_object()
        .context("Import source must contain a JSON object")?;
    let mut profile = Profile::default();

    let (servers, original_indices) = import_servers(object.get("serverList"), diagnostics);
    profile.servers = servers;
    profile.active_server_index = import_active_index(
        object.get("activeServerIndex"),
        &original_indices,
        diagnostics,
    );
    let (adapter_key, adapter_ipv4) = import_adapter(object.get("selectedInterface"), diagnostics);
    profile.adapter_key = adapter_key;
    profile.adapter_ipv4 = adapter_ipv4;
    profile.local_port_range = import_port_range(object.get("localPortRange"), diagnostics);
    profile.legacy_raknet = import_legacy_toggle(object.get("legacyRakNet"), diagnostics);
    Ok(profile)
}

fn import_servers(
    value: Option<&Value>,
    diagnostics: &mut Vec<String>,
) -> (Vec<SavedServer>, Vec<Option<usize>>) {
    let Some(value) = value else {
        diagnostics.push("serverList is missing; using an empty server list".to_owned());
        return (Vec::new(), Vec::new());
    };
    let Value::Array(rows) = value else {
        diagnostics.push("serverList is not an array; using an empty server list".to_owned());
        return (Vec::new(), Vec::new());
    };

    let mut servers = Vec::new();
    let mut original_indices = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let Some(row) = row.as_object() else {
            diagnostics.push(format!("serverList[{index}] is not an object; row skipped"));
            original_indices.push(None);
            continue;
        };
        let Some(name) = row.get("name").and_then(Value::as_str) else {
            diagnostics.push(format!(
                "serverList[{index}] has a missing or invalid name; row skipped"
            ));
            original_indices.push(None);
            continue;
        };
        let Some(address) = row.get("address").and_then(Value::as_str) else {
            diagnostics.push(format!(
                "serverList[{index}] has a missing or invalid address; row skipped"
            ));
            original_indices.push(None);
            continue;
        };
        if let Err(error) = address.parse::<Target>() {
            diagnostics.push(format!(
                "serverList[{index}] has an invalid address {address:?} ({error}); row skipped"
            ));
            original_indices.push(None);
            continue;
        }
        let mapped = servers.len();
        servers.push(SavedServer {
            name: name.to_owned(),
            address: address.to_owned(),
        });
        original_indices.push(Some(mapped));
    }
    (servers, original_indices)
}

fn import_active_index(
    value: Option<&Value>,
    original_indices: &[Option<usize>],
    diagnostics: &mut Vec<String>,
) -> Option<usize> {
    let Some(value) = value else {
        diagnostics.push("activeServerIndex is missing; using no active server".to_owned());
        return None;
    };
    let Some(index) = value.as_i64() else {
        diagnostics.push("activeServerIndex is not an integer; using no active server".to_owned());
        return None;
    };
    if index == -1 {
        return None;
    }
    if index < -1 {
        diagnostics.push(format!(
            "activeServerIndex {index} is invalid; using no active server"
        ));
        return None;
    }
    let index = usize::try_from(index).expect("non-negative index");
    if index >= original_indices.len() {
        diagnostics.push(format!(
            "activeServerIndex {index} is outside serverList; using no active server"
        ));
        return None;
    }
    match original_indices[index] {
        Some(mapped) => Some(mapped),
        None => {
            diagnostics.push(format!(
                "activeServerIndex {index} referred to an invalid server row; using no active server"
            ));
            None
        }
    }
}

fn import_adapter(value: Option<&Value>, diagnostics: &mut Vec<String>) -> (String, Ipv4Addr) {
    let fallback = || (DEFAULT_ADAPTER_KEY.to_owned(), DEFAULT_ADAPTER_IPV4);
    let Some(selected) = value.and_then(Value::as_object) else {
        diagnostics
            .push("selectedInterface is missing or invalid; using the default adapter".to_owned());
        return fallback();
    };
    let key = selected.get("ifKey").and_then(Value::as_str);
    let ipv4 = selected
        .get("ipv4")
        .and_then(Value::as_str)
        .and_then(|address| address.parse::<Ipv4Addr>().ok());
    match (key, ipv4) {
        (Some(key), Some(ipv4)) if !key.is_empty() => (key.to_owned(), ipv4),
        _ => {
            diagnostics.push(
                "selectedInterface has an invalid adapter key or IPv4 address; using the default adapter"
                    .to_owned(),
            );
            fallback()
        }
    }
}

fn import_port_range(value: Option<&Value>, diagnostics: &mut Vec<String>) -> [u16; 2] {
    let invalid = |diagnostics: &mut Vec<String>| {
        diagnostics.push(format!(
            "localPortRange is missing or invalid; using default range {}-{}",
            DEFAULT_PORT_RANGE[0], DEFAULT_PORT_RANGE[1]
        ));
        DEFAULT_PORT_RANGE
    };
    let Some(Value::Array(items)) = value else {
        return invalid(diagnostics);
    };
    if items.len() != 2 {
        return invalid(diagnostics);
    }
    let low = items[0]
        .as_u64()
        .and_then(|value| u16::try_from(value).ok());
    let high = items[1]
        .as_u64()
        .and_then(|value| u16::try_from(value).ok());
    match (low, high) {
        (Some(low), Some(high)) if valid_port_range([low, high]) => [low, high],
        _ => invalid(diagnostics),
    }
}

fn import_legacy_toggle(value: Option<&Value>, diagnostics: &mut Vec<String>) -> bool {
    match value {
        Some(Value::Bool(enabled)) => *enabled,
        _ => {
            diagnostics.push("legacyRakNet is missing or invalid; using enabled".to_owned());
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_dir(name: &str) -> PathBuf {
        let count = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "lancube-profile-test-{}-{count}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_profile_matches_the_contract() {
        let profile = Profile::default();
        assert!(profile.servers.is_empty());
        assert_eq!(profile.active_server_index, None);
        assert_eq!(profile.adapter_key, "default");
        assert_eq!(profile.adapter_ipv4, Ipv4Addr::UNSPECIFIED);
        assert_eq!(profile.local_port_range, [49000, 65535]);
        assert!(profile.legacy_raknet);
        profile.validate().unwrap();
    }

    #[test]
    fn creates_versioned_profile_and_reopens_it() {
        let dir = temp_dir("create");
        let path = dir.join("state.json");
        let mut store = Store::open(&path, None).unwrap();
        assert_eq!(store.profile(), &Profile::default());
        assert!(store.diagnostics().is_empty());

        let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk["version"], PROFILE_VERSION);
        assert_eq!(on_disk["activeServerIndex"], Value::Null);

        let mut profile = Profile::default();
        profile.servers.push(SavedServer {
            name: "Example".into(),
            address: "bedrock.example.com".into(),
        });
        profile.active_server_index = Some(0);
        profile.adapter_key = "eth0".into();
        profile.adapter_ipv4 = "192.0.2.10".parse().unwrap();
        profile.local_port_range = [50000, 50100];
        profile.legacy_raknet = false;
        store.replace(profile.clone()).unwrap();

        drop(store);
        let reopened = Store::open(&path, None).unwrap();
        assert_eq!(reopened.profile(), &profile);
        assert_eq!(reopened.diagnostics(), &[] as &[String]);
        let on_disk: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert!(on_disk["servers"][0].get("active").is_none());
        assert_eq!(on_disk["version"], PROFILE_VERSION);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn store_lock_is_exclusive_and_released_on_drop() {
        let dir = temp_dir("lock");
        let path = dir.join("state.json");
        let first = Store::open(&path, None).unwrap();
        let error = match Store::open(&path, None) {
            Ok(_) => panic!("second store should not acquire the lock"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("already open"),
            "unexpected error: {error:#}"
        );
        drop(first);
        let reopened = Store::open(&path, None).unwrap();
        assert_eq!(reopened.profile(), &Profile::default());
        drop(reopened);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn malformed_new_profile_errors_without_falling_back_to_import() {
        let dir = temp_dir("malformed-new");
        let path = dir.join("state.json");
        let import = dir.join("electron.json");
        fs::write(&path, "{not json").unwrap();
        fs::write(
            &import,
            r#"{"serverList":[],"activeServerIndex":-1,"selectedInterface":{"ifKey":"default","ipv4":"0.0.0.0"},"localPortRange":[49000,65535],"legacyRakNet":true}"#,
        )
        .unwrap();

        let error = match Store::open(&path, Some(&import)) {
            Ok(_) => panic!("malformed new profile must surface a recovery error"),
            Err(error) => error,
        };
        assert!(format!("{error:#}").contains("Could not load profile"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{not json");

        for bad in [
            r#"{"version":2,"servers":[],"activeServerIndex":null,"adapterKey":"default","adapterIpv4":"0.0.0.0","localPortRange":[49000,65535],"legacyRakNet":true}"#,
            r#"{"version":1,"servers":[]}"#,
            r#"{"version":1,"servers":[{"name":"A","address":"bad address"}],"activeServerIndex":null,"adapterKey":"default","adapterIpv4":"0.0.0.0","localPortRange":[49000,65535],"legacyRakNet":true}"#,
        ] {
            fs::write(&path, bad).unwrap();
            assert!(
                Store::open(&path, Some(&import)).is_err(),
                "malformed profile should error: {bad}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn malformed_import_does_not_create_new_state_and_can_be_retried() {
        let dir = temp_dir("malformed-import");
        let path = dir.join("state.json");
        let import = dir.join("electron.json");
        let malformed = r#"{"serverList":"#;
        fs::write(&import, malformed).unwrap();

        assert!(Store::open(&path, Some(&import)).is_err());
        assert!(!path.exists(), "failed import must not commit a new state");
        assert_eq!(fs::read_to_string(&import).unwrap(), malformed);

        fs::write(
            &import,
            r#"{"serverList":[{"name":"Example","address":"bedrock.example.com:19132","active":true}],"activeServerIndex":0}"#,
        )
        .unwrap();
        let store = Store::open(&path, Some(&import)).unwrap();
        assert_eq!(store.profile().servers.len(), 1);
        assert_eq!(store.profile().active_server_index, Some(0));
        assert!(
            !store.diagnostics().is_empty(),
            "partial import reports defaults"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_import_source_uses_defaults_and_missing_new_file_is_not_an_error() {
        let dir = temp_dir("missing");
        let path = dir.join("state.json");
        let missing_import = dir.join("missing-electron.json");
        let store = Store::open(&path, Some(&missing_import)).unwrap();
        assert_eq!(store.profile(), &Profile::default());
        assert!(store.diagnostics().is_empty());
        assert!(path.exists());
        drop(store);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn imports_real_profile_preserving_order_duplicates_and_remapped_active_index() {
        let dir = temp_dir("import");
        let path = dir.join("state.json");
        let import = dir.join("mcPrism-state.json");
        let source = r#"{
            "serverList": [
                {"name":"First","address":"bedrock.example.com:19132","active":false},
                {"name":"Broken","address":"not a valid address","active":true},
                {"name":"First copy","address":"bedrock.example.com:19132","active":false},
                {"name":42,"address":"192.0.2.2"},
                {"name":"Last","address":"192.0.2.3:19133","active":false}
            ],
            "activeServerIndex": 2,
            "interfaceList": [{"ifKey":"default","ipv4":"0.0.0.0","selected":false}],
            "selectedInterface": {"ifKey":"eth0","ipv4":"192.0.2.10"},
            "platform": "win32",
            "localPortRange": [50000, 50010],
            "legacyRakNet": false,
            "listeners": {"netherNet": true, "rakNet": false}
        }"#;
        fs::write(&import, source).unwrap();

        let store = Store::open(&path, Some(&import)).unwrap();
        let profile = store.profile().clone();
        assert_eq!(
            profile.servers,
            vec![
                SavedServer {
                    name: "First".into(),
                    address: "bedrock.example.com:19132".into(),
                },
                SavedServer {
                    name: "First copy".into(),
                    address: "bedrock.example.com:19132".into(),
                },
                SavedServer {
                    name: "Last".into(),
                    address: "192.0.2.3:19133".into(),
                },
            ]
        );
        assert_eq!(profile.active_server_index, Some(1));
        assert_eq!(profile.adapter_key, "eth0");
        assert_eq!(
            profile.adapter_ipv4,
            "192.0.2.10".parse::<Ipv4Addr>().unwrap()
        );
        assert_eq!(profile.local_port_range, [50000, 50010]);
        assert!(!profile.legacy_raknet);
        assert_eq!(store.diagnostics().len(), 2);
        assert!(
            store
                .diagnostics()
                .iter()
                .any(|line| line.contains("serverList[1]"))
        );
        assert!(
            store
                .diagnostics()
                .iter()
                .any(|line| line.contains("serverList[3]"))
        );
        assert_eq!(fs::read_to_string(&import).unwrap(), source);
        drop(store);

        let reopened = Store::open(&path, Some(&import)).unwrap();
        assert_eq!(reopened.profile(), &profile);
        assert!(reopened.diagnostics().is_empty());
        drop(reopened);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn active_index_pointing_at_dropped_or_out_of_range_row_becomes_none() {
        let dir = temp_dir("active");
        let path = dir.join("state.json");
        let import = dir.join("electron.json");
        for (raw_index, expected_needle) in [
            ("1", "invalid server row"),
            ("9", "outside serverList"),
            ("-2", "invalid"),
            ("\"0\"", "not an integer"),
        ] {
            let source = format!(
                r#"{{"serverList":[{{"name":"Good","address":"192.0.2.1"}},{{"name":"Bad","address":"bad address"}}],"activeServerIndex":{raw_index},"selectedInterface":{{"ifKey":"default","ipv4":"0.0.0.0"}},"localPortRange":[49000,65535],"legacyRakNet":true}}"#
            );
            fs::write(&import, source).unwrap();
            let store = Store::open(&path, Some(&import)).unwrap();
            assert_eq!(
                store.profile().active_server_index,
                None,
                "index {raw_index}"
            );
            assert!(
                store
                    .diagnostics()
                    .iter()
                    .any(|line| line.contains(expected_needle)),
                "index {raw_index}: {:?}",
                store.diagnostics()
            );
            drop(store);
            fs::remove_file(&path).unwrap();
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn partial_and_invalid_settings_use_defaults_with_diagnostics() {
        let dir = temp_dir("defaults");
        let path = dir.join("state.json");
        let import = dir.join("electron.json");
        let source = r#"{
            "serverList": [
                {"name":"Good","address":"192.0.2.1:19132"},
                "bad row"
            ],
            "activeServerIndex": 0,
            "selectedInterface": {"ifKey":"","ipv4":"999.0.0.1"},
            "localPortRange": [19132, 19132],
            "legacyRakNet": "yes"
        }"#;
        fs::write(&import, source).unwrap();
        let store = Store::open(&path, Some(&import)).unwrap();
        let profile = store.profile();
        assert_eq!(profile.servers.len(), 1);
        assert_eq!(profile.active_server_index, Some(0));
        assert_eq!(profile.adapter_key, "default");
        assert_eq!(profile.adapter_ipv4, Ipv4Addr::UNSPECIFIED);
        assert_eq!(profile.local_port_range, DEFAULT_PORT_RANGE);
        assert!(profile.legacy_raknet);
        assert_eq!(store.diagnostics().len(), 4, "{:?}", store.diagnostics());
        drop(store);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_replacement_leaves_old_state_intact() {
        let dir = temp_dir("replace");
        let path = dir.join("state.json");
        let mut store = Store::open(&path, None).unwrap();
        let before = fs::read_to_string(&path).unwrap();

        let mut invalid = Profile::default();
        invalid.servers.push(SavedServer {
            name: "Broken".into(),
            address: "bad address".into(),
        });
        assert!(store.replace(invalid.clone()).is_err());
        assert_eq!(store.profile(), &Profile::default());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);

        invalid.servers[0].address = "192.0.2.1".into();
        invalid.active_server_index = Some(2);
        assert!(store.replace(invalid).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), before);
        assert!(
            fs::read_dir(&dir).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-")),
            "failed replacement must clean temporary files"
        );

        let mut valid = Profile::default();
        valid.servers.push(SavedServer {
            name: "Good".into(),
            address: "192.0.2.1".into(),
        });
        valid.active_server_index = Some(0);
        store.replace(valid.clone()).unwrap();
        assert_eq!(store.profile(), &valid);
        drop(store);
        let reopened = Store::open(&path, None).unwrap();
        assert_eq!(reopened.profile(), &valid);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_atomic_replacement_keeps_current_profile_and_cleans_temp_files() {
        let dir = temp_dir("atomic-failure");
        let path = dir.join("state.json");
        let mut store = Store::open(&path, None).unwrap();
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();

        let replacement = Profile {
            legacy_raknet: false,
            ..Profile::default()
        };
        assert!(store.replace(replacement).is_err());
        assert_eq!(
            store.profile(),
            &Profile::default(),
            "in-memory state must not change"
        );
        assert!(
            fs::read_dir(&dir).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp-")),
            "failed atomic replacement must clean temporary files"
        );

        fs::remove_dir(&path).unwrap();
        let replacement = Profile {
            legacy_raknet: false,
            ..Profile::default()
        };
        store.replace(replacement.clone()).unwrap();
        assert_eq!(store.profile(), &replacement);
        drop(store);
        assert!(!Store::open(&path, None).unwrap().profile().legacy_raknet);
        fs::remove_dir_all(&dir).unwrap();
    }
}
