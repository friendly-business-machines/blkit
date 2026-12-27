//! Literal, explicitly selected dotenv settings with process overrides.
//! Preserve empty and non-UTF-8 values until a worker needs the setting.
use std::{collections::HashMap, ffi::OsString, path::Path};

pub(crate) struct Environment(HashMap<OsString, OsString>);

impl Environment {
    pub(crate) fn load<K: Into<OsString>, V: Into<OsString>>(
        env_file: Option<&Path>,
        environment: impl IntoIterator<Item = (K, V)>,
    ) -> Result<Self, &'static str> {
        let mut values = HashMap::new();
        if let Some(path) = env_file {
            let file = std::fs::File::open(path)
                .map_err(|_| "env-file must be readable UTF-8 dotenv data")?;
            let parsed = dotenv::EnvLoader::with_reader(file)
                .sequence(dotenv::EnvSequence::InputOnly)
                .substitution(false)
                .load()
                .map_err(|_| "env-file must be readable, valid UTF-8 dotenv data")?;
            values.extend(
                parsed
                    .into_iter()
                    .map(|(name, value)| (setting_key(name.into()), OsString::from(value))),
            );
        }
        values.extend(
            environment
                .into_iter()
                .map(|(name, value)| (setting_key(name.into()), value.into())),
        );
        Ok(Self(values))
    }

    #[cfg(feature = "remote-persistence")]
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.0.contains_key(&setting_key(name.into()))
    }

    #[cfg(feature = "inference-worker")]
    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().filter_map(|name| name.to_str())
    }

    pub(crate) fn get(&self, name: &str) -> Result<Option<&str>, ()> {
        self.0
            .get(&setting_key(name.into()))
            .map(|value| value.to_str().ok_or(()))
            .transpose()
    }
}

fn setting_key(name: OsString) -> OsString {
    #[cfg(windows)]
    {
        name.to_ascii_uppercase()
    }
    #[cfg(not(windows))]
    {
        name
    }
}
