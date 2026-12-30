//! One sign-in for all the AWS profiles that share it: each program would open a page of its own in the browser.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde_json::Value;

use crate::{
    catalog::Catalog,
    hop::{Cluster, Profile, Route},
    live::{self, LiveError},
    paths,
};

/// Enough for a password and a second factor.
const TIMEOUT: Duration = Duration::from_secs(120);
/// How long a sign-in is trusted without asking again.
const KEPT: Duration = Duration::from_secs(300);
/// A check without a sign-in takes less.
const QUICK: Duration = Duration::from_secs(4);

#[derive(Default)]
struct SignIn {
    done: Option<Instant>,
    /// When nobody signed in, and whether they cancelled.
    ignored: Option<(Instant, bool)>,
}

static SIGN_INS: Mutex<BTreeMap<String, Arc<Mutex<SignIn>>>> = Mutex::new(BTreeMap::new());
static ASKING: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether a refresh is probably waiting for the user, in the browser.
pub fn is_signing_in() -> bool {
    ASKING.lock().expect("no holder panics").is_some_and(|since| since.elapsed() > QUICK)
}

/// Makes sure that the user has signed in, one profile at a time. If they ignore the page, those that
/// were waiting for the same sign-in do not open another one.
pub(crate) fn sign_in(catalog: &Catalog, profile: &str) -> Result<(), LiveError> {
    let Some(session) = std::fs::read_to_string(config()?).ok().and_then(|c| session(&c, profile)) else {
        return Ok(());
    };
    once(&session, || {
        let profile = Profile { name: profile.into(), region: None };
        ASKING.lock().expect("no holder panics").replace(Instant::now());
        let command = profile.command(&["sts", "get-caller-identity"]);
        let result = live::ask(catalog, &Route::default(), &command, TIMEOUT);
        ASKING.lock().expect("no holder panics").take();
        match result {
            Ok(output) if output.success() => Ok(()),
            Ok(output) => Err(LiveError::Failed(live::reason(&output.stderr))),
            Err(LiveError::Timeout) => Err(LiveError::SignIn),
            Err(error) => Err(error),
        }
    })
}

fn once(session: &str, ask: impl FnOnce() -> Result<(), LiveError>) -> Result<(), LiveError> {
    let since = Instant::now();
    let sign_in = SIGN_INS.lock().expect("no holder panics").entry(session.into()).or_default().clone();
    let mut sign_in = sign_in.lock().expect("no holder panics");
    if let Some((_, was_cancelled)) = sign_in.ignored.filter(|(t, _)| *t >= since) {
        return Err(if was_cancelled { LiveError::Cancelled } else { LiveError::SignIn });
    }
    if sign_in.done.is_some_and(|t| t.elapsed() < KEPT) {
        return Ok(());
    }
    let result = ask();
    match &result {
        Ok(()) => sign_in.done = Some(Instant::now()),
        Err(LiveError::SignIn) => sign_in.ignored = Some((Instant::now(), false)),
        Err(LiveError::Cancelled) => sign_in.ignored = Some((Instant::now(), true)),
        // Perhaps only this profile does not work.
        Err(_) => {}
    }
    result
}

/// The AWS profile that `kubectl` uses for a cluster of EKS.
pub(crate) fn cluster_profile(catalog: &Catalog, cluster: &Cluster) -> Option<String> {
    let command = cluster.command(&["config", "view", "--minify", "-o", "json"]);
    let text = live::one(catalog, &Route::default(), &command).ok()?;
    exec_profile(&serde_json::from_str(&text).ok()?)
}

fn exec_profile(config: &Value) -> Option<String> {
    let exec = &config["users"][0]["user"]["exec"];
    let mut args = exec["args"].as_array()?.iter().filter_map(Value::as_str);
    let given = args.by_ref().find(|a| *a == "--profile").and_then(|_| args.next());
    let variable = || {
        let variables = exec["env"].as_array()?;
        variables.iter().find(|v| v["name"] == "AWS_PROFILE")?["value"].as_str()
    };
    given.or_else(variable).map(String::from)
}

fn config() -> Result<PathBuf, LiveError> {
    Ok(match std::env::var_os("AWS_CONFIG_FILE") {
        Some(file) => file.into(),
        None => paths::home()?.join(".aws").join("config"),
    })
}

/// The sign-in that a profile needs, directly, through another profile, or through a program such as `aws-vault`.
fn session(config: &str, profile: &str) -> Option<String> {
    let mut profiles: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    let mut name = "";
    for line in config.lines().map(str::trim).filter(|l| !l.starts_with(['#', ';'])) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.split(']').next()) {
            // The other sections, such as those of the sessions, are not profiles.
            let section = section.trim();
            name = section.strip_prefix("profile ").map_or(if section == "default" { section } else { "" }, str::trim);
        } else if let Some((key, value)) = line.split_once('=') {
            profiles.entry(name).or_default().insert(key.trim(), value.trim());
        }
    }
    profiles.remove("");
    let mut at = profile;
    // More steps than this are a cycle.
    for _ in 0..8 {
        let settings = profiles.get(at)?;
        if let Some(session) = settings.get("sso_session").or_else(|| settings.get("sso_start_url")) {
            return Some(session.to_string());
        }
        let through = settings.get("credential_process").and_then(|command| {
            let mut words = command.split_whitespace().map(|w| w.trim_matches('"'));
            words.find(|w| *w != at && profiles.contains_key(w))
        });
        at = settings.get("source_profile").copied().or(through)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_sign_in_that_profiles_share() {
        let config = "[default]\nregion=x\n[profile a]\ncredential_process=aws-vault export --format=json a-sso\n\
            [profile a-sso]\nsso_session = trust\n[sso-session trust]\nsso_start_url=https://x\n\
            [profile b]\nsource_profile=a\n[profile old]\nsso_start_url=https://y\n\
            [profile l1]\nsource_profile=l2\n[profile l2]\nsource_profile=l1\n";
        for (profile, expected) in
            [("a", Some("trust")), ("b", Some("trust")), ("old", Some("https://y")), ("default", None), ("l1", None)]
        {
            assert_eq!(session(config, profile).as_deref(), expected, "{profile}");
        }
        let kube = serde_json::json!({"users": [{"user": {"exec": {"args": ["--profile", "a", "eks"], "env": null}}}]});
        assert_eq!(exec_profile(&kube).as_deref(), Some("a"));
    }

    #[test]
    fn an_ignored_sign_in_is_not_asked_again_to_who_waits() {
        let asked = Mutex::new(0);
        let ask = |result: fn() -> Result<(), LiveError>| {
            once("test", || {
                *asked.lock().unwrap() += 1;
                std::thread::sleep(Duration::from_millis(200));
                result()
            })
        };
        let ignore = || ask(|| Err(LiveError::SignIn));
        std::thread::scope(|s| {
            let all: Vec<_> = (0..3).map(|_| s.spawn(ignore)).collect();
            assert!(all.into_iter().all(|t| matches!(t.join().unwrap(), Err(LiveError::SignIn))));
        });
        assert_eq!(*asked.lock().unwrap(), 1);
        assert!(ask(|| Ok(())).is_ok() && ask(|| Ok(())).is_ok(), "a later request asks again, then trusts it");
        assert_eq!(*asked.lock().unwrap(), 2);
    }
}
