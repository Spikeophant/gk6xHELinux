//! What is on layer 3, by name. The keyboard cannot tell, so this computer
//! remembers what it stored there.
use super::keys::rows;
use super::remap::{Map, storable};
use crate::decode::{binding, position};
use crate::{Result, keymap};
use serde_json::{Map as Object, Value, json};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub enum Does {
    Action(u32),
    /// The name of a macro.
    Macro(String),
}

/// By slot of the GK68. Keys that are not here do what is built in.
pub type Keys = BTreeMap<usize, Does>;

#[derive(Clone, Default, PartialEq)]
pub struct Layer {
    pub keys: Keys,
    /// What keys do together with Fn.
    pub combos: Keys,
    /// NAME: {"type": TEXT} or {"press": ["lctrl+c", ...]}.
    pub macros: BTreeMap<String, Value>,
}

/// Without what is in it, since macros may be private.
impl fmt::Debug for Layer {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Layer")
    }
}

fn keys(part: &Object<String, Value>) -> Result<Keys> {
    let mut out = Keys::new();
    for (key, action) in part {
        let slot = keymap::target(key)?;
        let action = action
            .as_str()
            .ok_or_else(|| Error::other(format!("The action of {key} is not a text")))?;
        let does = match action.strip_prefix("macro:") {
            Some(name) => Does::Macro(name.into()),
            None => Does::Action(keymap::action(action)?),
        };
        if out.insert(slot, does).is_some() {
            return Err(Error::other(format!("{key} is listed twice")));
        }
    }
    Ok(out)
}

fn named(keys: &Keys) -> Value {
    let action = |does: &Does| match does {
        Does::Action(0) => "none".into(),
        Does::Action(action) => binding(*action),
        Does::Macro(name) => format!("macro:{name}"),
    };
    keys.iter().map(|(&slot, does)| (position(slot), Value::from(action(does)))).collect::<Object<_, _>>().into()
}

impl Layer {
    /// "keys" and "fn" with KEY: ACTION or KEY: "macro:NAME", and "macros".
    pub fn parse(file: &Value) -> Result<Self> {
        let all = file.as_object().ok_or_else(|| Error::other("Expected a JSON object"))?;
        if let Some(other) = all.keys().find(|k| !["keys", "fn", "macros"].contains(&k.as_str())) {
            return Err(Error::other(format!("Unknown part {other}. Expected keys, fn or macros")));
        }
        let none = Object::new();
        let part = |name: &str| match all.get(name) {
            None => Ok(&none),
            Some(Value::Object(part)) => Ok(part),
            Some(_) => Err(Error::other(format!("{name} is not a JSON object"))),
        };
        let macros = part("macros")?.iter().map(|(name, what)| (name.clone(), what.clone())).collect();
        Ok(Self { keys: keys(part("keys")?)?, combos: keys(part("fn")?)?, macros })
    }

    pub fn json(&self) -> Value {
        json!({ "keys": named(&self.keys), "fn": named(&self.combos), "macros": self.macros })
    }
}

/// Whether a key can change on layer 3, or in its Fn combos.
pub fn can_change(slot: usize, combo: bool) -> bool {
    keymap::is_target(slot)
        && rows().iter().flatten().any(|key| key.slot == slot)
        && !(combo && super::remap::changes_layer(slot))
}

/// What a key can do besides playing a macro.
pub fn choices() -> impl Iterator<Item = u32> {
    keymap::actions().filter(|&action| storable(action))
}

fn part(map: Map) -> &'static str {
    match map {
        Map::Plain => "keys",
        Map::Fn => "fn",
        Map::Macros => "macros",
    }
}

/// The file about layer 3. A part that is missing is not known.
pub struct Memory(pub(super) Option<PathBuf>);

impl Memory {
    pub fn here() -> Result<Self> {
        Ok(Self::at(crate::state_dir()?.join("semitek-layer3.json")))
    }

    pub fn at(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn read(&self) -> Object<String, Value> {
        let text = self.0.as_ref().and_then(|path| fs::read(path).ok());
        text.and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    /// The whole layer, if all of it is known.
    pub fn layer(&self) -> Option<Layer> {
        let known = self.read();
        let all = [Map::Plain, Map::Fn, Map::Macros].iter().all(|map| known.contains_key(part(*map)));
        all.then(|| Layer::parse(&known.into()).ok())?
    }

    /// Before anything changes, so that nothing wrong is left if the rest never runs.
    /// Gives what is true still, the parts that will not change.
    pub(super) fn forget(&self, changing: &[Map]) -> Result<Object<String, Value>> {
        let mut known = self.read();
        for map in changing {
            known.remove(part(*map));
        }
        match self.0.as_ref().map_or(Ok(()), fs::remove_file) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(known),
        }
    }

    pub(super) fn keep(&self, mut known: Object<String, Value>, layer: &Layer, changed: &[Map]) -> Result<()> {
        let Some(path) = &self.0 else {
            return Ok(());
        };
        let mut all = layer.json();
        for map in changed {
            known.insert(part(*map).into(), all[part(*map)].take());
        }
        let path = path.to_str().ok_or_else(|| Error::other("The path is not valid UTF-8"))?;
        crate::save(path, &known.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layer_survives_its_file() {
        let file = serde_json::from_str(include_str!("../../layers/gk64-example.json")).unwrap();
        let mut layer = Layer::parse(&file).unwrap();
        // Every key with every action it can have, some of them odd to write.
        let slots = || (0..128).filter(|&slot| can_change(slot, false));
        assert_eq!(slots().count(), 62);
        for (n, action) in choices().enumerate() {
            layer.keys.insert(slots().nth(n % 62).unwrap(), Does::Action(action));
            assert!(Layer::parse(&layer.json()).unwrap() == layer, "{action:x}");
            // Later on no letters are left to type the phrase with.
            if let Err(e) = super::super::remap::Change::of(&layer) {
                assert!(e.to_string().contains("Too many"), "{e}");
            }
        }
        assert_eq!(slots().filter(|&slot| can_change(slot, true)).count(), 58);
    }
}
