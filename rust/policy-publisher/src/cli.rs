//! The command line of `evidence_publisher.sh` as a `clap` command: a top level with `--self-test` and eight
//! subcommands whose options all take exactly one value (`--opt value` or `--opt=value`, any order, the last repeat
//! wins, no abbreviations). A closed list (`choices`) is checked by the value parser. A parse error is returned as one
//! line of clap's message (the caller wraps it in `CLI_USAGE_ERROR`); `-h` returns clap's help text.

use std::collections::BTreeMap;

use clap::{Arg, ArgAction, Command};

pub struct Opt {
    pub flag: &'static str,
    pub required: bool,
    pub choices: Option<Vec<String>>,
    pub help: Option<&'static str>,
}

pub struct Sub {
    pub name: &'static str,
    pub about: &'static str,
    pub opts: Vec<Opt>,
}

pub enum Parsed {
    /// `-h` before or after a subcommand: the help text to print.
    Help(String),
    Ok {
        self_test: bool,
        cmd: Option<&'static str>,
        values: BTreeMap<&'static str, String>,
    },
}

/// The option's id and long name: the flag without its `--`.
fn long(o: &Opt) -> &'static str {
    o.flag.trim_start_matches('-')
}

fn arg(o: &Opt) -> Arg {
    let mut a = Arg::new(long(o)).long(long(o)).required(o.required);
    if let Some(choices) = &o.choices {
        let listed = choices.join(", ");
        a = a.help(format!(
            "{}[one of: {listed}]",
            o.help.map(|h| format!("{h} ")).unwrap_or_default()
        ));
        let choices = choices.clone();
        a = a.value_parser(move |v: &str| {
            if choices.iter().any(|c| c == v) {
                Ok(v.to_string())
            } else {
                Err(format!("choose from {}", choices.join(", ")))
            }
        });
    } else if let Some(h) = o.help {
        a = a.help(h);
    }
    a
}

fn command(subs: &[Sub]) -> Command {
    let top = Command::new(crate::SCRIPT_NAME)
        .about("hybrid evidence publisher (plan_26072506 Phase 2)")
        .disable_help_subcommand(true)
        .args_override_self(true)
        .arg(
            Arg::new("self_test")
                .long("self-test")
                .action(ArgAction::SetTrue)
                .help("run the built-in self-test and exit"),
        );
    subs.iter().fold(top, |top, sub| {
        top.subcommand(
            Command::new(sub.name)
                .about(sub.about)
                .args(sub.opts.iter().map(arg)),
        )
    })
}

pub fn parse(argv: &[String], subs: &[Sub]) -> Result<Parsed, String> {
    let argv = std::iter::once(crate::SCRIPT_NAME).chain(argv.iter().map(String::as_str));
    let matches = match command(subs).try_get_matches_from(argv) {
        Ok(m) => m,
        Err(e) if !e.use_stderr() => return Ok(Parsed::Help(e.render().to_string())),
        Err(e) => return Err(policy_gate::cli::usage_message(&e)),
    };
    let self_test = matches.get_flag("self_test");
    let Some((name, found)) = matches.subcommand() else {
        return Ok(Parsed::Ok {
            self_test,
            cmd: None,
            values: BTreeMap::new(),
        });
    };
    let sub = subs
        .iter()
        .find(|s| s.name == name)
        .expect("clap only matches declared subcommands");
    let values = sub
        .opts
        .iter()
        .filter_map(|o| {
            found
                .get_one::<String>(long(o))
                .map(|v| (o.flag, v.clone()))
        })
        .collect();
    Ok(Parsed::Ok {
        self_test,
        cmd: Some(sub.name),
        values,
    })
}
