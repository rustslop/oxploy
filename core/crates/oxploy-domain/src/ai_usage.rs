//! Token usage, prices and server-sent event framing for the AI gateway.

use serde_json::Value;

/// Micro-dollars in one cent.
pub const MICRO_PER_CENT: i64 = 10_000;
const WEB_SEARCH_MICRO: i64 = 10_000;
const LONG_PROMPT_TOKENS: i64 = 100_000;

/// Prices of one model, in nano-dollars per token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    /// Uncached input.
    pub input: i64,
    /// Five-minute cache write.
    pub cache_write_5m: i64,
    /// One-hour cache write.
    pub cache_write_1h: i64,
    /// Cache read.
    pub cache_read: i64,
    /// Output.
    pub output: i64,
}

const fn rates(input: i64, cache_read: i64, output: i64) -> Rates {
    Rates {
        input,
        cache_write_5m: input + input / 4,
        cache_write_1h: input * 2,
        cache_read,
        output,
    }
}

const HIGHEST: Rates = rates(10_000, 1_000, 50_000);

/// How a request is priced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Price {
    /// A model in the built-in table.
    Listed(Rates),
    /// An unlisted model on an Anthropic provider, charged at the highest listed rates.
    Assumed(Rates),
    /// An unlisted model elsewhere: one cent for every started thousand tokens.
    Flat,
}

impl Price {
    /// Name stored with the usage record.
    #[must_use]
    pub const fn source(self) -> &'static str {
        match self {
            Self::Listed(_) => "table",
            Self::Assumed(_) => "assumed",
            Self::Flat => "flat",
        }
    }

    /// Cost in micro-dollars, rounded up.
    #[must_use]
    pub fn cost_micro(self, usage: &Usage, us_only: bool) -> i64 {
        let total = usage.total();
        let mut rates = match self {
            Self::Flat => {
                return (total.saturating_add(999) / 1000).saturating_mul(MICRO_PER_CENT);
            }
            Self::Listed(rates) | Self::Assumed(rates) => rates,
        };
        let prompt = total.saturating_sub(usage.output);
        if rates == HAIKU_5_5 && prompt > LONG_PROMPT_TOKENS {
            rates = HAIKU_5_5_LONG;
        }
        let unsplit = usage.cache_write.saturating_sub(usage.cache_write_1h).max(0);
        let nano = [
            (usage.input, rates.input),
            (unsplit, rates.cache_write_5m),
            (usage.cache_write_1h, rates.cache_write_1h),
            (usage.cache_read, rates.cache_read),
            (usage.output, rates.output),
        ]
        .iter()
        .fold(0_i64, |sum, (tokens, rate)| sum.saturating_add(tokens.saturating_mul(*rate)));
        let nano = if us_only { nano.saturating_add(nano / 10) } else { nano };
        (nano.saturating_add(999) / 1000)
            .saturating_add(usage.web_searches.saturating_mul(WEB_SEARCH_MICRO))
    }
}

const HAIKU_5_5: Rates = rates(100, 10, 500);
const HAIKU_5_5_LONG: Rates = rates(500, 50, 2_500);

fn listed(model: &str) -> Option<Rates> {
    let name = model.strip_suffix("-latest").unwrap_or(model);
    let name = match name.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => name,
    };
    Some(match name {
        "claude-fable-5-2" | "claude-mythos-5-2" => rates(8_000, 200, 40_000),
        "claude-fable-5-1" | "claude-mythos-5-1" => rates(10_000, 250, 50_000),
        "claude-fable-5" | "claude-mythos-5" => rates(10_000, 1_000, 50_000),
        "claude-opus-5-6" | "claude-opus-5-5" => rates(4_000, 200, 20_000),
        "claude-opus-5" | "claude-opus-4-8" | "claude-opus-4-7" | "claude-opus-4-6"
        | "claude-opus-4-5" => rates(5_000, 500, 25_000),
        "claude-opus-4-1" | "claude-opus-4" => rates(15_000, 1_500, 75_000),
        "claude-sonnet-5-6" | "claude-sonnet-5-5" => rates(2_000, 100, 10_000),
        "claude-sonnet-5" => rates(2_000, 200, 10_000),
        "claude-sonnet-4-6" | "claude-sonnet-4-5" | "claude-sonnet-4" => rates(3_000, 300, 15_000),
        "claude-haiku-5-5" => HAIKU_5_5,
        "claude-haiku-4-5" => rates(1_000, 100, 5_000),
        _ => return None,
    })
}

/// The price of `model` on a provider of the given kind.
#[must_use]
pub fn price_for(model: &str, anthropic: bool) -> Price {
    match listed(model) {
        Some(rates) => Price::Listed(rates),
        None if anthropic => Price::Assumed(HIGHEST),
        None => Price::Flat,
    }
}

/// Tokens of one request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Uncached input tokens.
    pub input: i64,
    /// Output tokens.
    pub output: i64,
    /// Cache write tokens, both lifetimes.
    pub cache_write: i64,
    /// The part of `cache_write` kept for one hour.
    pub cache_write_1h: i64,
    /// Cache read tokens.
    pub cache_read: i64,
    /// Web searches run by the provider.
    pub web_searches: i64,
}

impl Usage {
    /// Every token billed.
    #[must_use]
    pub fn total(&self) -> i64 {
        self.input
            .saturating_add(self.output)
            .saturating_add(self.cache_write)
            .saturating_add(self.cache_read)
    }

    /// Take over every count present in a provider's `usage` object. Counts in
    /// streams are cumulative, so a later value replaces an earlier one.
    pub fn merge(&mut self, usage: &Value) {
        let read = |path: &str| usage.pointer(path).and_then(Value::as_i64).map(|n| n.max(0));
        if let Some(n) = read("/input_tokens").or_else(|| read("/prompt_tokens")) {
            self.input = n;
        }
        if let Some(n) = read("/output_tokens").or_else(|| read("/completion_tokens")) {
            self.output = n;
        }
        if let Some(n) = read("/cache_creation_input_tokens") {
            self.cache_write = n;
        }
        if let Some(n) = read("/cache_creation/ephemeral_1h_input_tokens") {
            self.cache_write_1h = n;
        }
        if let Some(n) = read("/cache_read_input_tokens") {
            self.cache_read = n;
        }
        if let Some(n) = read("/server_tool_use/web_search_requests") {
            self.web_searches = n;
        }
    }
}

/// A rough token count for text whose real count is not known.
#[must_use]
pub fn estimate_tokens(bytes: usize) -> i64 {
    i64::try_from(bytes / 4).unwrap_or(i64::MAX)
}

/// Split the first complete server-sent event off `buffer`, blank line included.
pub fn take_event(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let mut index = 0;
    while index < buffer.len() {
        if buffer[index] == b'\n' {
            let rest = &buffer[index + 1..];
            let gap = if rest.first() == Some(&b'\n') {
                Some(1)
            } else if rest.starts_with(b"\r\n") {
                Some(2)
            } else {
                None
            };
            if let Some(gap) = gap {
                let tail = buffer.split_off(index + 1 + gap);
                return Some(std::mem::replace(buffer, tail));
            }
        }
        index += 1;
    }
    None
}

/// The JSON of an event's `data` lines.
#[must_use]
pub fn event_data(event: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(event).ok()?;
    let data: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect();
    serde_json::from_str(&data.join("\n")).ok()
}

/// What a streamed answer has reported so far.
#[derive(Debug, Default)]
pub struct StreamTally {
    /// Counts reported by the provider.
    pub usage: Usage,
    /// Whether the provider sent its final counts.
    pub complete: bool,
    /// The model named by the provider.
    pub model: Option<String>,
    text_bytes: usize,
}

impl StreamTally {
    /// Read one event of any of the three streaming formats.
    pub fn observe(&mut self, data: &Value) {
        let kind = data.get("type").and_then(Value::as_str).unwrap_or_default();
        if let Some(model) = data
            .pointer("/message/model")
            .or_else(|| data.pointer("/response/model"))
            .or_else(|| data.get("model"))
            .and_then(Value::as_str)
        {
            self.model = Some(model.to_owned());
        }
        if let Some(usage) = data.pointer("/message/usage") {
            self.usage.merge(usage);
        }
        if let Some(usage) = data.pointer("/response/usage").filter(|u| u.is_object()) {
            self.usage.merge(usage);
            self.complete = true;
        }
        if let Some(usage) = data.get("usage").filter(|u| u.is_object()) {
            self.usage.merge(usage);
            self.complete = true;
        }
        let mut deltas: Vec<&Value> = Vec::new();
        if let Some(delta) = data.get("delta") {
            if kind.starts_with("response.") {
                deltas.push(delta);
            } else {
                deltas.extend(
                    ["text", "partial_json", "thinking"].iter().filter_map(|k| delta.get(*k)),
                );
            }
        }
        for choice in data.get("choices").and_then(Value::as_array).into_iter().flatten() {
            deltas.extend(choice.pointer("/delta/content"));
            let calls = choice.pointer("/delta/tool_calls").and_then(Value::as_array);
            for call in calls.into_iter().flatten() {
                deltas.extend(call.pointer("/function/arguments"));
            }
        }
        self.text_bytes += deltas.iter().filter_map(|d| d.as_str()).map(str::len).sum::<usize>();
    }

    /// The counts to charge. A stream that ended early is charged at least for
    /// the text that arrived, and for `input_estimate` when no input was reported.
    #[must_use]
    pub fn charged(&self, input_estimate: i64) -> Usage {
        let mut usage = self.usage;
        if !self.complete {
            usage.output = usage.output.max(estimate_tokens(self.text_bytes));
            if usage.total().saturating_sub(usage.output) == 0 {
                usage.input = input_estimate;
            }
        }
        usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cache_tokens_are_priced_by_their_own_rates() {
        let mut usage = Usage::default();
        usage.merge(&json!({"input_tokens": 1000, "output_tokens": 1000,
            "cache_creation_input_tokens": 2000, "cache_read_input_tokens": 4000,
            "cache_creation": {"ephemeral_1h_input_tokens": 1000}}));
        let price = price_for("claude-opus-5-6-20260101", true);
        assert_eq!(price.cost_micro(&usage, false), 4_000 + 5_000 + 8_000 + 800 + 20_000);
    }

    #[test]
    fn unknown_models_are_priced_explicitly() {
        assert_eq!(price_for("claude-next", true).source(), "assumed");
        assert_eq!(price_for("local-model", false), Price::Flat);
        let usage = Usage { input: 3, output: 2, ..Usage::default() };
        assert_eq!(Price::Flat.cost_micro(&usage, false), MICRO_PER_CENT);
    }

    #[test]
    fn events_split_on_either_line_ending() {
        let mut buffer = b"data: {\"a\":1}\r\n\r\ndata: {\"a\":2}\n\ndata: {".to_vec();
        let first = take_event(&mut buffer).and_then(|e| event_data(&e));
        let second = take_event(&mut buffer).and_then(|e| event_data(&e));
        assert_eq!((first, second), (Some(json!({"a":1})), Some(json!({"a":2}))));
        assert!(take_event(&mut buffer).is_none());
        assert_eq!(buffer, b"data: {");
    }
}
