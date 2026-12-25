//! Reads command line arguments: some positions, options with a value, and switches.

use std::str::FromStr;

#[derive(Debug, Default)]
pub struct Args {
    positions: Vec<String>,
    /// Option and value. The value of a switch is empty.
    options: Vec<(String, String)>,
}

impl Args {
    /// `options` take a value, `switches` do not. Everything else that starts with "--" is an
    /// error, so that a typing mistake does not go unnoticed.
    pub fn parse(raw: &[String], options: &[&str], switches: &[&str]) -> Result<Args, String> {
        let mut args = Args::default();
        let mut raw = raw.iter();
        while let Some(word) = raw.next() {
            if options.contains(&word.as_str()) {
                let value = raw.next().ok_or(format!("{word} needs a value"))?;
                args.options.push((word.clone(), value.clone()));
            } else if switches.contains(&word.as_str()) {
                args.options.push((word.clone(), String::new()));
            } else if word.starts_with("--") {
                return Err(format!("unknown option {word}"));
            } else {
                args.positions.push(word.clone());
            }
        }
        Ok(args)
    }

    /// The arguments that are not options. There must be one for each name.
    pub fn positions<const N: usize>(&self, names: [&str; N]) -> Result<[&str; N], String> {
        if let Some(name) = names.get(self.positions.len()) {
            return Err(format!("{name} is missing"));
        }
        if let Some(extra) = self.positions.get(N) {
            return Err(format!("unexpected argument {extra}"));
        }
        Ok(std::array::from_fn(|i| self.positions[i].as_str()))
    }

    pub fn has(&self, name: &str) -> bool {
        self.text(name).is_some()
    }

    /// When an option is repeated, the last one counts.
    pub fn text(&self, name: &str) -> Option<&str> {
        let mut found = self.options.iter().rev().filter(|option| option.0 == name);
        found.next().map(|option| option.1.as_str())
    }

    pub fn number<T: FromStr>(&self, name: &str, default: T) -> Result<T, String> {
        match self.text(name) {
            None => Ok(default),
            Some(text) => text.parse().map_err(|_| format!("{name} cannot be {text}")),
        }
    }

    /// One of a few words. The first one is the default.
    pub fn choice<T: Copy>(&self, name: &str, choices: &[(&str, T)]) -> Result<T, String> {
        let Some(text) = self.text(name) else {
            return Ok(choices[0].1);
        };
        match choices.iter().find(|choice| choice.0 == text) {
            Some(choice) => Ok(choice.1),
            None => {
                let words: Vec<&str> = choices.iter().map(|choice| choice.0).collect();
                Err(format!("{name} is {}, not {text}", words.join(" or ")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Args;

    fn parse(line: &str) -> Result<Args, String> {
        let words: Vec<String> = line.split_whitespace().map(String::from).collect();
        Args::parse(&words, &["--threads", "--drive"], &["--plain"])
    }

    #[test]
    fn reads_positions_and_options_in_any_order() {
        let args = parse("in --threads 3 out --plain").unwrap();
        assert_eq!(args.positions(["<in>", "<out>"]), Ok(["in", "out"]));
        assert_eq!(args.number("--threads", 6), Ok(3));
        assert!(args.has("--plain"));
    }

    #[test]
    fn uses_defaults() {
        let args = parse("").unwrap();
        assert_eq!(args.number("--threads", 6), Ok(6));
        assert_eq!(args.choice("--drive", &[("right", 1), ("left", 2)]), Ok(1));
        assert!(!args.has("--plain"));
    }

    #[test]
    fn explains_mistakes() {
        assert_eq!(parse("--thread 3").unwrap_err(), "unknown option --thread");
        assert_eq!(parse("--threads").unwrap_err(), "--threads needs a value");
        let args = parse("in --threads many --drive up").unwrap();
        assert_eq!(
            args.positions(["<in>", "<out>"]).unwrap_err(),
            "<out> is missing"
        );
        assert_eq!(args.positions([]).unwrap_err(), "unexpected argument in");
        assert_eq!(
            args.number("--threads", 6).unwrap_err(),
            "--threads cannot be many"
        );
        assert_eq!(
            args.choice("--drive", &[("right", 1), ("left", 2)])
                .unwrap_err(),
            "--drive is right or left, not up"
        );
    }
}
