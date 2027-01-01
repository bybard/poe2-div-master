use serde::Serialize;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitWindow {
    pub hits: u32,
    pub period: u64,
    pub penalty: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitState {
    pub hits: u32,
    pub period: u64,
    pub active_penalty: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RateLimitWait {
    pub wait_seconds: u64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct BudgetWindow {
    pub hits: u32,
    pub limit: u32,
    pub period: u64,
    pub remaining: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchBudget {
    pub known: bool,
    pub windows: Vec<BudgetWindow>,
    pub close_to_timeout: bool,
    pub wait_seconds: Option<u64>,
    pub summary: String,
}

#[derive(Debug)]
pub struct RateLimiter {
    windows: Vec<LimitWindow>,
    last_state: Vec<LimitState>,
    request_times: Vec<Instant>,
    blocked_until: Option<Instant>,
    budget_name: &'static str,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::named("Search")
    }
}

impl RateLimiter {
    pub fn named(budget_name: &'static str) -> Self {
        Self {
            windows: Vec::new(),
            last_state: Vec::new(),
            request_times: Vec::new(),
            blocked_until: None,
            budget_name,
        }
    }

    pub fn wait_needed(&self) -> Option<RateLimitWait> {
        let now = Instant::now();
        if let Some(until) = self.blocked_until {
            if until > now {
                let secs = until.saturating_duration_since(now).as_secs().max(1);
                return Some(RateLimitWait {
                    wait_seconds: secs,
                    message: format!("Trade site rate limit: wait {secs}s."),
                });
            }
        }

        for state in &self.last_state {
            if state.active_penalty > 0 {
                return Some(RateLimitWait {
                    wait_seconds: state.active_penalty,
                    message: format!(
                        "Trade site rate limit penalty: wait {}s.",
                        state.active_penalty
                    ),
                });
            }
        }

        for window in &self.windows {
            let state_hits = self
                .last_state
                .iter()
                .find(|s| s.period == window.period)
                .map(|s| s.hits)
                .unwrap_or(0);
            let our_hits = self.hits_in_period(window.period);
            let hits = state_hits.max(our_hits);
            if hits >= window.hits {
                let wait = self.seconds_until_slot(window, hits, state_hits);
                if wait > 0 {
                    return Some(RateLimitWait {
                        wait_seconds: wait,
                        message: format!(
                            "Trade {} budget is full ({}/{} in {}s). Wait {wait}s.",
                            self.budget_name.to_ascii_lowercase(),
                            hits, window.hits, window.period
                        ),
                    });
                }
            }
        }
        None
    }

    pub fn record_request(&mut self) {
        let now = Instant::now();
        self.request_times.push(now);
        let horizon = Duration::from_secs(6 * 60 * 60 + 60);
        self.request_times
            .retain(|t| now.saturating_duration_since(*t) <= horizon);
        if let Some(until) = self.blocked_until {
            if until <= now {
                self.blocked_until = None;
            }
        }
    }

    pub fn observe_headers(&mut self, headers: &HashMap<String, String>, status: u16) {
        if let Some(rule_header) = headers.get("x-rate-limit-rules") {
            for rule in rule_header.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                let rule_key = format!("x-rate-limit-{}", rule.to_ascii_lowercase());
                let state_key = format!("{rule_key}-state");
                if let Some(limit) = headers.get(&rule_key) {
                    self.windows = parse_windows(limit);
                }
                if let Some(state) = headers.get(&state_key) {
                    self.last_state = parse_states(state);
                }
            }
        }

        let mut wait = 0u64;
        for state in &self.last_state {
            if state.active_penalty > 0 {
                wait = wait.max(state.active_penalty);
            }
        }
        if status == 429 {
            if let Some(retry) = headers.get("retry-after").and_then(|v| v.parse::<u64>().ok()) {
                wait = wait.max(retry);
            }
            if wait == 0 {
                wait = self
                    .windows
                    .iter()
                    .zip(self.last_state.iter())
                    .filter(|(w, s)| s.hits >= w.hits)
                    .map(|(w, _)| w.penalty.max(w.period))
                    .max()
                    .unwrap_or(60);
            }
        }
        if wait > 0 {
            self.blocked_until = Some(Instant::now() + Duration::from_secs(wait));
        }
    }

    pub fn snapshot(&self) -> SearchBudget {
        let wait = self.wait_needed();
        if self.windows.is_empty() {
            return SearchBudget {
                known: false,
                windows: Vec::new(),
                close_to_timeout: wait.is_some(),
                wait_seconds: wait.as_ref().map(|w| w.wait_seconds),
                summary: format!("{} budget is unknown until the first {}.", self.budget_name, self.budget_name.to_ascii_lowercase()),
            };
        }

        let windows: Vec<BudgetWindow> = self
            .windows
            .iter()
            .map(|window| {
                let state_hits = self
                    .last_state
                    .iter()
                    .find(|s| s.period == window.period)
                    .map(|s| s.hits)
                    .unwrap_or(0);
                let hits = state_hits.max(self.hits_in_period(window.period));
                BudgetWindow {
                    hits,
                    limit: window.hits,
                    period: window.period,
                    remaining: window.hits.saturating_sub(hits),
                }
            })
            .collect();

        let close_to_timeout = wait.is_some()
            || windows.iter().any(|window| window.remaining <= 1);
        let parts: Vec<String> = windows
            .iter()
            .map(|window| {
                format!(
                    "{} left of {} in {}s",
                    window.remaining, window.limit, window.period
                )
            })
            .collect();
        let mut summary = format!("{} budget: {}.", self.budget_name, parts.join("; "));
        if let Some(wait) = &wait {
            summary.push_str(&format!(" Timeout active: wait {}s.", wait.wait_seconds));
        } else if close_to_timeout {
            summary.push_str(" Timeout is close.");
        }

        SearchBudget {
            known: true,
            windows,
            close_to_timeout,
            wait_seconds: wait.map(|w| w.wait_seconds),
            summary,
        }
    }

    fn hits_in_period(&self, period: u64) -> u32 {
        let now = Instant::now();
        let window = Duration::from_secs(period);
        self.request_times
            .iter()
            .filter(|t| now.saturating_duration_since(**t) < window)
            .count() as u32
    }

    fn seconds_until_slot(&self, window: &LimitWindow, hits: u32, state_hits: u32) -> u64 {
        let now = Instant::now();
        let period = Duration::from_secs(window.period);
        let mut times: Vec<Instant> = self
            .request_times
            .iter()
            .copied()
            .filter(|t| now.saturating_duration_since(*t) < period)
            .collect();
        times.sort();

        if state_hits > times.len() as u32 {
            // Other clients on this IP spent part of the budget. Wait a full period.
            return window.period.max(1);
        }
        if times.len() as u32 >= window.hits {
            let idx = times.len() - window.hits as usize;
            let oldest_relevant = times[idx];
            let elapsed = now.saturating_duration_since(oldest_relevant);
            if elapsed >= period {
                return 0;
            }
            return (period - elapsed).as_secs().max(1);
        }
        if hits >= window.hits {
            return window.period.max(1);
        }
        0
    }
}

pub fn parse_windows(header: &str) -> Vec<LimitWindow> {
    header
        .split(',')
        .filter_map(|part| {
            let bits: Vec<&str> = part.trim().split(':').collect();
            if bits.len() != 3 {
                return None;
            }
            Some(LimitWindow {
                hits: bits[0].parse().ok()?,
                period: bits[1].parse().ok()?,
                penalty: bits[2].parse().ok()?,
            })
        })
        .collect()
}

pub fn parse_states(header: &str) -> Vec<LimitState> {
    header
        .split(',')
        .filter_map(|part| {
            let bits: Vec<&str> = part.trim().split(':').collect();
            if bits.len() != 3 {
                return None;
            }
            Some(LimitState {
                hits: bits[0].parse().ok()?,
                period: bits[1].parse().ok()?,
                active_penalty: bits[2].parse().ok()?,
            })
        })
        .collect()
}

pub fn headers_to_map(headers: &reqwest::header::HeaderMap) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (name, value) in headers.iter() {
        if let Ok(v) = value.to_str() {
            map.insert(name.as_str().to_ascii_lowercase(), v.to_string());
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_live_search_limit_headers() {
        let windows = parse_windows("5:10:60,15:60:300,30:300:1800,300:21600:3600");
        assert_eq!(windows.len(), 4);
        assert_eq!(windows[0].hits, 5);
        assert_eq!(windows[0].period, 10);
        assert_eq!(windows[3].hits, 300);
        let states = parse_states("1:10:0,2:60:0,2:300:0,3:21600:0");
        assert_eq!(states[1].hits, 2);
        assert_eq!(states[0].active_penalty, 0);
    }

    #[test]
    fn blocks_when_window_is_full() {
        let mut limiter = RateLimiter::default();
        let mut headers = HashMap::new();
        headers.insert("x-rate-limit-rules".into(), "Ip".into());
        headers.insert(
            "x-rate-limit-ip".into(),
            "5:10:60,15:60:300,30:300:1800,300:21600:3600".into(),
        );
        headers.insert("x-rate-limit-ip-state".into(), "5:10:0,5:60:0,5:300:0,5:21600:0".into());
        limiter.observe_headers(&headers, 200);
        let wait = limiter.wait_needed().expect("should wait");
        assert!(wait.wait_seconds >= 1);
    }

    #[test]
    fn does_not_retry_and_honors_retry_after_on_429() {
        let mut limiter = RateLimiter::default();
        let mut headers = HashMap::new();
        headers.insert("retry-after".into(), "60".into());
        headers.insert("x-rate-limit-rules".into(), "Ip".into());
        headers.insert("x-rate-limit-ip".into(), "5:10:60".into());
        headers.insert("x-rate-limit-ip-state".into(), "5:10:60".into());
        limiter.observe_headers(&headers, 429);
        let wait = limiter.wait_needed().expect("429 must wait");
        assert!(wait.wait_seconds >= 59);
    }

    #[test]
    fn snapshot_reports_remaining_and_close_timeout() {
        let mut limiter = RateLimiter::default();
        let mut headers = HashMap::new();
        headers.insert("x-rate-limit-rules".into(), "Ip".into());
        headers.insert("x-rate-limit-ip".into(), "5:10:60,15:60:300".into());
        headers.insert("x-rate-limit-ip-state".into(), "4:10:0,4:60:0".into());
        limiter.observe_headers(&headers, 200);
        let budget = limiter.snapshot();
        assert!(budget.known);
        assert_eq!(budget.windows[0].remaining, 1);
        assert!(budget.close_to_timeout);
        assert!(budget.summary.contains("Timeout is close"));
    }
}
