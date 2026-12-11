//! Model tokens a harness used, read from its log.
//!
//! Claude Code with `--output-format stream-json` ends a run with a `result`
//! line that totals the tokens, per model under `modelUsage` or overall under
//! `usage` (then for the model its `system` line announced). Other harnesses
//! say nothing the runner can read, so their usage is not reported.
//!
//! While the run goes on, each `assistant` line carries its message's usage:
//! [`progress`] adds them up, so usage is reported as it grows, and the
//! [`Meter`] reports only what each reading adds, the final `result` included.

use std::collections::BTreeMap;

use serde_json::Value;

/// Tokens one model used.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ModelUsage {
    /// The model, as the harness names it.
    pub model: String,
    /// Tokens read, besides cache reads.
    pub input_tokens: u64,
    /// Tokens written.
    pub output_tokens: u64,
    /// Tokens read from the prompt cache.
    pub cache_read_tokens: u64,
    /// Tokens written to the prompt cache.
    pub cache_write_tokens: u64,
}

/// The usage `log` reports, per model; empty when it reports none.
pub fn parse(log: &str) -> Vec<ModelUsage> {
    let mut announced = None;
    let mut result = None;
    for line in log.lines() {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        match value["type"].as_str() {
            Some("system") => {
                if let Some(model) = value["model"].as_str() {
                    announced = Some(model.to_owned());
                }
            }
            // A resumed run writes another result; the last one counts.
            Some("result") => result = Some(value),
            _ => {}
        }
    }
    let Some(result) = result else {
        return Vec::new();
    };
    let count = |value: &Value, key: &str| value[key].as_u64().unwrap_or_default();
    if let Some(models) = result["modelUsage"].as_object() {
        let mut usage: Vec<ModelUsage> = models
            .iter()
            .map(|(model, usage)| ModelUsage {
                model: model.clone(),
                input_tokens: count(usage, "inputTokens"),
                output_tokens: count(usage, "outputTokens"),
                cache_read_tokens: count(usage, "cacheReadInputTokens"),
                cache_write_tokens: count(usage, "cacheCreationInputTokens"),
            })
            .filter(|usage| usage.total() > 0)
            .collect();
        usage.sort_by(|a, b| a.model.cmp(&b.model));
        return usage;
    }
    let usage = &result["usage"];
    let (Some(model), true) = (announced, usage.is_object()) else {
        return Vec::new();
    };
    let usage = ModelUsage {
        model,
        input_tokens: count(usage, "input_tokens"),
        output_tokens: count(usage, "output_tokens"),
        cache_read_tokens: count(usage, "cache_read_input_tokens"),
        cache_write_tokens: count(usage, "cache_creation_input_tokens"),
    };
    if usage.total() > 0 {
        vec![usage]
    } else {
        Vec::new()
    }
}

/// The usage `log`'s assistant messages report so far, per model: what a
/// run used before its `result` totals it. A message logged more than once
/// counts once, at its largest.
pub fn progress(log: &str) -> Vec<ModelUsage> {
    let mut messages: BTreeMap<String, ModelUsage> = BTreeMap::new();
    let mut unnamed = Vec::new();
    for line in log.lines() {
        if !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if value["type"] != "assistant" {
            continue;
        }
        let message = &value["message"];
        let (Some(model), Some(usage)) = (message["model"].as_str(), message.get("usage")) else {
            continue;
        };
        let count = |key: &str| usage[key].as_u64().unwrap_or_default();
        let read = ModelUsage {
            model: model.to_owned(),
            input_tokens: count("input_tokens"),
            output_tokens: count("output_tokens"),
            cache_read_tokens: count("cache_read_input_tokens"),
            cache_write_tokens: count("cache_creation_input_tokens"),
        };
        match message["id"].as_str() {
            Some(id) => {
                let kept = messages.entry(id.to_owned()).or_insert_with(|| ModelUsage {
                    model: read.model.clone(),
                    ..ModelUsage::default()
                });
                kept.input_tokens = kept.input_tokens.max(read.input_tokens);
                kept.output_tokens = kept.output_tokens.max(read.output_tokens);
                kept.cache_read_tokens = kept.cache_read_tokens.max(read.cache_read_tokens);
                kept.cache_write_tokens = kept.cache_write_tokens.max(read.cache_write_tokens);
            }
            None => unnamed.push(read),
        }
    }
    let mut totals: BTreeMap<String, ModelUsage> = BTreeMap::new();
    for usage in messages.into_values().chain(unnamed) {
        let total = totals
            .entry(usage.model.clone())
            .or_insert_with(|| ModelUsage {
                model: usage.model.clone(),
                ..ModelUsage::default()
            });
        total.input_tokens = total.input_tokens.saturating_add(usage.input_tokens);
        total.output_tokens = total.output_tokens.saturating_add(usage.output_tokens);
        total.cache_read_tokens = total
            .cache_read_tokens
            .saturating_add(usage.cache_read_tokens);
        total.cache_write_tokens = total
            .cache_write_tokens
            .saturating_add(usage.cache_write_tokens);
    }
    totals
        .into_values()
        .filter(|usage| usage.total() > 0)
        .collect()
}

/// What a round reported so far, per model, so that each report carries
/// only what is new: usage reports add up.
#[derive(Debug, Default)]
pub struct Meter {
    reported: BTreeMap<String, ModelUsage>,
}

impl Meter {
    /// What `totals`, the round's usage so far, adds to what was reported,
    /// per model; it counts as reported from now on. A total below what was
    /// reported takes nothing back.
    pub fn delta(&mut self, totals: Vec<ModelUsage>) -> Vec<ModelUsage> {
        let mut added = Vec::new();
        for total in totals {
            let reported = self
                .reported
                .entry(total.model.clone())
                .or_insert_with(|| ModelUsage {
                    model: total.model.clone(),
                    ..ModelUsage::default()
                });
            let more = ModelUsage {
                model: total.model.clone(),
                input_tokens: total.input_tokens.saturating_sub(reported.input_tokens),
                output_tokens: total.output_tokens.saturating_sub(reported.output_tokens),
                cache_read_tokens: total
                    .cache_read_tokens
                    .saturating_sub(reported.cache_read_tokens),
                cache_write_tokens: total
                    .cache_write_tokens
                    .saturating_sub(reported.cache_write_tokens),
            };
            reported.input_tokens = reported.input_tokens.max(total.input_tokens);
            reported.output_tokens = reported.output_tokens.max(total.output_tokens);
            reported.cache_read_tokens = reported.cache_read_tokens.max(total.cache_read_tokens);
            reported.cache_write_tokens = reported.cache_write_tokens.max(total.cache_write_tokens);
            if more.total() > 0 {
                added.push(more);
            }
        }
        added
    }
}

/// Tokens so far, counted as the harness's lines arrive.
#[derive(Debug, Default)]
pub struct Tally {
    /// Rounds that ended.
    done: (u64, u64),
    /// The round running.
    round: (u64, u64),
    /// The message already counted: a harness may repeat it.
    message: Option<String>,
}

impl Tally {
    /// Counts what `line` says, and whether it changed the totals.
    pub fn observe(&mut self, line: &str) -> bool {
        if !line.contains("\"usage\"") {
            return false;
        }
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            return false;
        };
        let count = |usage: &Value| {
            (
                usage["input_tokens"].as_u64().unwrap_or_default(),
                usage["output_tokens"].as_u64().unwrap_or_default(),
            )
        };
        match value["type"].as_str() {
            Some("assistant") => {
                let message = value["message"]["id"].as_str().map(str::to_owned);
                if message.is_some() && message == self.message {
                    return false;
                }
                self.message = message;
                let (input, output) = count(&value["message"]["usage"]);
                self.round.0 = self.round.0.saturating_add(input);
                self.round.1 = self.round.1.saturating_add(output);
                true
            }
            // The turn's own total replaces what was counted along it.
            Some("result") => {
                let (input, output) = count(&value["usage"]);
                self.done.0 = self.done.0.saturating_add(input);
                self.done.1 = self.done.1.saturating_add(output);
                self.round = (0, 0);
                true
            }
            _ => false,
        }
    }

    /// Keeps the totals of the round that ended.
    pub fn next_round(&mut self) {
        let (input, output) = self.totals();
        self.done = (input, output);
        self.round = (0, 0);
    }

    /// Input and output tokens so far.
    pub fn totals(&self) -> (u64, u64) {
        (
            self.done.0.saturating_add(self.round.0),
            self.done.1.saturating_add(self.round.1),
        )
    }
}

impl ModelUsage {
    /// Every token, cache reads and writes included.
    pub fn total(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.output_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_result_counts_per_model() {
        let log = r#"{"type":"system","subtype":"init","model":"claude-opus-5-5"}
not json: a line the harness printed
{"type":"assistant","message":{"usage":{"input_tokens":5}}}
{"type":"result","usage":{"input_tokens":1}}
{"type":"result","usage":{"input_tokens":10},"modelUsage":{
"claude-opus-5-5":{"inputTokens":1200,"outputTokens":300,"cacheReadInputTokens":5000,"cacheCreationInputTokens":40},
"claude-haiku-5-5":{"inputTokens":80,"outputTokens":20},
"unused":{"inputTokens":0}}}"#
            .replace("{\n", "{")
            .replace(",\n\"", ",\"");
        assert_eq!(
            parse(&log),
            [
                ModelUsage {
                    model: "claude-haiku-5-5".to_owned(),
                    input_tokens: 80,
                    output_tokens: 20,
                    ..ModelUsage::default()
                },
                ModelUsage {
                    model: "claude-opus-5-5".to_owned(),
                    input_tokens: 1200,
                    output_tokens: 300,
                    cache_read_tokens: 5000,
                    cache_write_tokens: 40,
                },
            ]
        );
    }

    #[test]
    fn progress_counts_each_message_once_at_its_largest() {
        let log = r#"{"type":"system","model":"claude-opus-5-5"}
{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":1,"cache_read_input_tokens":100}}}
{"type":"assistant","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":40,"cache_read_input_tokens":100}}}
{"type":"assistant","message":{"id":"m2","model":"claude-opus-5-5","usage":{"input_tokens":5,"output_tokens":7}}}
{"type":"assistant","message":{"id":"m3","model":"claude-haiku-5-5","usage":{"input_tokens":2,"output_tokens":3}}}
{"type":"assistant","message":{"id":"m4","usage":{"input_tokens":9}}}"#;
        assert_eq!(
            progress(log),
            [
                ModelUsage {
                    model: "claude-haiku-5-5".to_owned(),
                    input_tokens: 2,
                    output_tokens: 3,
                    ..ModelUsage::default()
                },
                ModelUsage {
                    model: "claude-opus-5-5".to_owned(),
                    input_tokens: 15,
                    output_tokens: 47,
                    cache_read_tokens: 100,
                    cache_write_tokens: 0,
                },
            ]
        );
    }

    #[test]
    fn a_meter_reports_only_what_is_new_and_takes_nothing_back() {
        let usage = |input, output| ModelUsage {
            model: "claude-opus-5-5".to_owned(),
            input_tokens: input,
            output_tokens: output,
            ..ModelUsage::default()
        };
        let mut meter = Meter::default();
        assert_eq!(meter.delta(vec![usage(100, 10)]), [usage(100, 10)]);
        assert!(meter.delta(vec![usage(100, 10)]).is_empty(), "nothing new");
        // The result totals the round: only the rest is reported.
        assert_eq!(meter.delta(vec![usage(120, 30)]), [usage(20, 20)]);
        assert_eq!(
            meter.delta(vec![usage(110, 50)]),
            [usage(0, 20)],
            "a smaller input total takes nothing back"
        );
    }

    #[test]
    fn without_models_the_total_goes_to_the_announced_one() {
        let log = "{\"type\":\"system\",\"model\":\"claude-sonnet-5-5\"}\n\
                   {\"type\":\"result\",\"usage\":{\"input_tokens\":7,\"output_tokens\":3,\
                   \"cache_read_input_tokens\":2}}\n";
        let usage = parse(log);
        assert_eq!(usage.len(), 1);
        assert_eq!(
            (usage[0].model.as_str(), usage[0].total()),
            ("claude-sonnet-5-5", 12)
        );

        assert!(parse("{\"type\":\"result\",\"usage\":{\"input_tokens\":7}}").is_empty());
        assert!(parse("codex printed this\n").is_empty());
    }
}
