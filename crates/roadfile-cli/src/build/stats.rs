//! Numbers about a build, for `<out>.json`.

use std::fmt::Display;

#[derive(Default)]
pub struct Stats(Vec<(&'static str, String)>);

impl Stats {
    pub fn add(&mut self, name: &'static str, value: impl Display) {
        self.0.push((name, value.to_string()))
    }

    /// Also shows the number while the build runs.
    pub fn report(&mut self, name: &'static str, value: impl Display) {
        println!("  {name}: {value}");
        self.add(name, value)
    }

    pub fn append(&mut self, mut later: Stats) {
        self.0.append(&mut later.0)
    }

    pub fn to_json(&self) -> String {
        let fields: Vec<String> = self
            .0
            .iter()
            .map(|(name, value)| format!("\"{name}\":{value}"))
            .collect();
        format!("{{{}}}", fields.join(","))
    }
}
