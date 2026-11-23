//! Scheduled cleaning. A systemd user timer wakes `purge-cli notify-due` once
//! a day; it sends a reminder when a clean is due. The clean itself runs the
//! next time Purge is opened. Purge never cleans in the background.

use crate::env::Env;
use crate::store::Settings;

const DAY: i64 = 86400;

/// When the next clean is due, if cleaning automatically is on.
pub fn next_due(s: &Settings) -> Option<i64> {
    if !s.auto_clean {
        return None;
    }
    let base = s.last_auto_clean.or(s.auto_clean_enabled_at)?;
    Some(base + s.clean_interval.days() * DAY)
}

pub fn is_due(s: &Settings, now: i64) -> bool {
    next_due(s).is_some_and(|d| now >= d)
}

pub fn timer_units(cli: &str) -> (String, String) {
    let service = format!(
        "[Unit]\nDescription=Purge cleaning reminder\n\n[Service]\nType=oneshot\nExecStart={cli} notify-due\n"
    );
    let timer = "[Unit]\nDescription=Check daily whether a Purge clean is due\n\n[Timer]\nOnCalendar=daily\nOnStartupSec=10min\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n".to_string();
    (service, timer)
}

/// Install or remove the reminder timer to match the setting.
pub fn sync_timer(env: &Env, s: &Settings) -> std::io::Result<()> {
    let dir = env.config.join("systemd/user");
    let svc = dir.join("purge-reminder.service");
    let tmr = dir.join("purge-reminder.timer");
    if s.auto_clean {
        let cli = crate::integration::sibling_binary("purge-cli");
        let (a, b) = timer_units(&cli);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&svc, a)?;
        std::fs::write(&tmr, b)?;
        if !env.sandboxed {
            let _ = crate::process::run_ok(&["systemctl", "--user", "daemon-reload"], 15);
            let _ = crate::process::run_ok(
                &[
                    "systemctl",
                    "--user",
                    "enable",
                    "--now",
                    "purge-reminder.timer",
                ],
                15,
            );
        }
    } else {
        if !env.sandboxed {
            let _ = crate::process::run_ok(
                &[
                    "systemctl",
                    "--user",
                    "disable",
                    "--now",
                    "purge-reminder.timer",
                ],
                15,
            );
        }
        let _ = std::fs::remove_file(&svc);
        let _ = std::fs::remove_file(&tmr);
        if !env.sandboxed {
            let _ = crate::process::run_ok(&["systemctl", "--user", "daemon-reload"], 15);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::CleanInterval;

    #[test]
    fn due_dates() {
        let mut s = Settings {
            auto_clean: true,
            clean_interval: CleanInterval::Weekly,
            auto_clean_enabled_at: Some(0),
            ..Default::default()
        };
        assert_eq!(next_due(&s), Some(7 * DAY));
        assert!(!is_due(&s, 6 * DAY));
        assert!(is_due(&s, 7 * DAY));
        s.last_auto_clean = Some(10 * DAY);
        assert_eq!(next_due(&s), Some(17 * DAY));
        s.auto_clean = false;
        assert!(!is_due(&s, 100 * DAY));
    }
}
