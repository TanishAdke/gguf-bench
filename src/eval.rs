use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EvalTask {
    pub id: String,
    pub category: String,
    pub prompt: String,
    pub checker: String,
    pub expected: Value,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,
}

fn default_max_tokens() -> u32 {
    128
}

#[derive(Debug, Clone, Serialize)]
pub struct EvalGrade {
    pub passed: bool,
    pub reason: String,
}

pub fn load_eval_tasks(path: &Path) -> io::Result<Vec<EvalTask>> {
    let file = File::open(path)?;
    let reader = BufReader::new(file);
    let mut tasks = Vec::new();
    for (idx, line) in reader.lines().enumerate() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let task: EvalTask = serde_json::from_str(trimmed).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Invalid JSONL on line {}: {e}", idx + 1),
            )
        })?;
        tasks.push(task);
    }
    Ok(tasks)
}

pub fn grade_response(task: &EvalTask, raw_output: &str) -> EvalGrade {
    let cleaned = raw_output
        .replace("<|im_end|>", "")
        .replace("<|endoftext|>", "")
        .trim()
        .to_string();

    match task.checker.as_str() {
        "contains" => {
            let needle = task.expected.as_str().unwrap_or("");
            if cleaned.to_lowercase().contains(&needle.to_lowercase()) {
                EvalGrade {
                    passed: true,
                    reason: "matched expected substring".to_string(),
                }
            } else {
                EvalGrade {
                    passed: false,
                    reason: format!("expected '{needle}', got '{}'", truncate(&cleaned, 80)),
                }
            }
        }
        "exact" => {
            let expected = task.expected.as_str().unwrap_or("").trim();
            if cleaned.eq_ignore_ascii_case(expected) {
                EvalGrade {
                    passed: true,
                    reason: "exact match".to_string(),
                }
            } else {
                EvalGrade {
                    passed: false,
                    reason: format!("expected '{expected}', got '{}'", truncate(&cleaned, 80)),
                }
            }
        }
        "json_keys" => {
            let json_str = extract_code_or_text(&cleaned);
            let parsed: Result<Value, _> = serde_json::from_str(&json_str);
            match parsed {
                Ok(Value::Object(map)) => {
                    let keys: Vec<String> = task
                        .expected
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let missing: Vec<&String> =
                        keys.iter().filter(|k| !map.contains_key(*k)).collect();
                    if missing.is_empty() {
                        EvalGrade {
                            passed: true,
                            reason: "valid JSON with required keys".to_string(),
                        }
                    } else {
                        EvalGrade {
                            passed: false,
                            reason: format!("missing keys: {:?}", missing),
                        }
                    }
                }
                Ok(_) => EvalGrade {
                    passed: false,
                    reason: "JSON parsed but is not an object".to_string(),
                },
                Err(e) => EvalGrade {
                    passed: false,
                    reason: format!("invalid JSON: {e}"),
                },
            }
        }
        "json_kv" => {
            let json_str = extract_code_or_text(&cleaned);
            let parsed: Result<Value, _> = serde_json::from_str(&json_str);
            match (parsed, task.expected.as_object()) {
                (Ok(Value::Object(actual)), Some(expected)) => {
                    for (k, ev) in expected {
                        match actual.get(k) {
                            Some(av) if av == ev => {}
                            Some(av) => {
                                return EvalGrade {
                                    passed: false,
                                    reason: format!("key '{k}': expected {ev}, got {av}"),
                                };
                            }
                            None => {
                                return EvalGrade {
                                    passed: false,
                                    reason: format!("missing key '{k}'"),
                                };
                            }
                        }
                    }
                    EvalGrade {
                        passed: true,
                        reason: "exact JSON key-value match".to_string(),
                    }
                }
                (Err(e), _) => EvalGrade {
                    passed: false,
                    reason: format!("invalid JSON: {e}"),
                },
                _ => EvalGrade {
                    passed: false,
                    reason: "JSON object mismatch".to_string(),
                },
            }
        }
        "python_assert" => {
            let code = extract_code_or_text(&cleaned);
            let assertion = task.expected.as_str().unwrap_or("");
            run_python_assert(&code, assertion, Duration::from_secs(3))
        }
        other => EvalGrade {
            passed: false,
            reason: format!("unsupported checker '{other}'"),
        },
    }
}

fn extract_code_or_text(text: &str) -> String {
    if let Some(start) = text.find("```") {
        let rest = &text[start + 3..];
        let after_lang = if let Some(nl) = rest.find('\n') {
            &rest[nl + 1..]
        } else {
            rest
        };
        if let Some(end) = after_lang.find("```") {
            return after_lang[..end].trim().to_string();
        }
        return after_lang.trim().to_string();
    }
    text.trim().to_string()
}

fn run_python_assert(code: &str, assertion: &str, timeout: Duration) -> EvalGrade {
    let script = format!("{code}\n\n{assertion}\n");
    let mut child = match Command::new("python")
        .arg("-I")
        .arg("-c")
        .arg(&script)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return EvalGrade {
                passed: false,
                reason: format!("failed to run python: {e}"),
            }
        }
    };

    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if status.success() {
                    return EvalGrade {
                        passed: true,
                        reason: "python assertions passed".to_string(),
                    };
                }
                let mut err = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use std::io::Read;
                    let _ = stderr.read_to_string(&mut err);
                }
                let last_line = err.lines().last().unwrap_or("assertion failed");
                return EvalGrade {
                    passed: false,
                    reason: truncate(last_line, 120),
                };
            }
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return EvalGrade {
                        passed: false,
                        reason: format!("python timed out after {}s", timeout.as_secs()),
                    };
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return EvalGrade {
                    passed: false,
                    reason: format!("wait error: {e}"),
                };
            }
        }
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    let single = s.replace('\n', " ");
    if single.chars().count() <= max_chars {
        single
    } else {
        let mut out: String = single.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extracts_fenced_code() {
        let input = "```python\ndef fib(n):\n    return n\n```";
        assert_eq!(extract_code_or_text(input), "def fib(n):\n    return n");
    }

    #[test]
    fn grades_json_kv() {
        let task = EvalTask {
            id: "t".into(),
            category: "json".into(),
            prompt: "".into(),
            checker: "json_kv".into(),
            expected: json!({"port": 5432, "tls": false}),
            max_tokens: 32,
        };
        assert!(grade_response(&task, "```json\n{\"port\":5432,\"tls\":false}\n```").passed);
        assert!(!grade_response(&task, "{\"port\":5433,\"tls\":false}").passed);
    }
}
