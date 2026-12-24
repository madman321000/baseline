use std::collections::HashMap;

use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use serde::Serialize;

use crate::error::{ConnectorError, Result};

const HEADER: [&str; 13] = [
    "Workout Start",
    "Workout End",
    "Exercise",
    "Weight",
    "Reps",
    "Notes",
    "Kcal",
    "Distance",
    "Duration",
    "Category",
    "Name",
    "Bodyweight",
    "Set type",
];

const KG_PER_LB: f64 = 0.453_592_37;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SetType {
    Normal,
    Warmup,
    Dropset,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RepCountSet {
    pub line: usize,
    pub hash: String,
    pub workout_start: DateTime<Utc>,
    pub workout_end: DateTime<Utc>,
    pub exercise: String,
    pub weight_kg: Option<f64>,
    pub reps: Option<u32>,
    pub notes: String,
    pub duration_s: Option<u32>,
    pub category: Option<String>,
    pub routine: Option<String>,
    pub bodyweight_kg: Option<f64>,
    pub set_type: SetType,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RowIssue {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ParsedExport {
    pub sets: Vec<RepCountSet>,
    pub issues: Vec<RowIssue>,
}

pub fn parse_csv(text: &str) -> Result<ParsedExport> {
    parse_csv_in(text, &Local)
}

pub fn parse_csv_in<Tz: TimeZone>(text: &str, zone: &Tz) -> Result<ParsedExport> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut records = split_records(text).into_iter();
    let header = records
        .next()
        .ok_or_else(|| ConnectorError::Format("RepCount export is empty".into()))?;
    if header.1 != HEADER {
        return Err(ConnectorError::Format(
            "RepCount export has an unexpected header row".into(),
        ));
    }
    let mut out = ParsedExport::default();
    let mut seen: HashMap<Vec<String>, usize> = HashMap::new();
    for (line, fields) in records {
        if fields.iter().all(|f| f.is_empty()) {
            continue;
        }
        match parse_row(line, &fields, zone, &mut seen) {
            Ok(set) => out.sets.push(set),
            Err(message) => out.issues.push(RowIssue { line, message }),
        }
    }
    Ok(out)
}

fn split_records(text: &str) -> Vec<(usize, Vec<String>)> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut line = 1;
    let mut start = 1;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => fields.push(std::mem::take(&mut field)),
            '\r' if !quoted && chars.peek() == Some(&'\n') => {}
            '\n' if !quoted => {
                fields.push(std::mem::take(&mut field));
                records.push((start, std::mem::take(&mut fields)));
                start = line + 1;
            }
            _ => field.push(c),
        }
        if c == '\n' {
            line += 1;
        }
    }
    if !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        records.push((start, fields));
    }
    records
}

fn parse_row<Tz: TimeZone>(
    line: usize,
    fields: &[String],
    zone: &Tz,
    seen: &mut HashMap<Vec<String>, usize>,
) -> std::result::Result<RepCountSet, String> {
    if fields.len() != HEADER.len() {
        return Err(format!(
            "expected {} columns, found {}",
            HEADER.len(),
            fields.len()
        ));
    }
    let workout_start = local_time(&fields[0], "Workout Start", zone)?;
    let workout_end = local_time(&fields[1], "Workout End", zone)?;
    if fields[2].trim().is_empty() {
        return Err("Exercise is blank".into());
    }
    let weight_kg = optional_number::<f64>(&fields[3], "Weight")?.map(|lb| lb * KG_PER_LB);
    let reps = optional_number::<u32>(&fields[4], "Reps")?;
    let duration_s = optional_number::<u32>(&fields[8], "Duration")?;
    let bodyweight_kg = optional_number::<f64>(&fields[11], "Bodyweight")?.map(|lb| lb * KG_PER_LB);
    let set_type = match fields[12].trim() {
        "normal" => SetType::Normal,
        "warmup" => SetType::Warmup,
        "dropset" => SetType::Dropset,
        other => return Err(format!("unknown set type {other:?}")),
    };

    let occurrence = seen
        .entry(fields.to_vec())
        .and_modify(|n| *n += 1)
        .or_insert(0);
    Ok(RepCountSet {
        line,
        hash: content_hash(fields, *occurrence),
        workout_start,
        workout_end,
        exercise: fields[2].clone(),
        weight_kg,
        reps,
        notes: fields[5].clone(),
        duration_s,
        category: non_blank(&fields[9]),
        routine: non_blank(&fields[10]),
        bodyweight_kg,
        set_type,
    })
}

fn non_blank(s: &str) -> Option<String> {
    (!s.trim().is_empty()).then(|| s.to_string())
}

fn optional_number<T: std::str::FromStr>(
    s: &str,
    column: &str,
) -> std::result::Result<Option<T>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    s.parse()
        .map(Some)
        .map_err(|_| format!("{column} is not a valid number: {s:?}"))
}

fn local_time<Tz: TimeZone>(
    s: &str,
    column: &str,
    zone: &Tz,
) -> std::result::Result<DateTime<Utc>, String> {
    let naive = NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%d %H:%M")
        .map_err(|_| format!("{column} is not a 'YYYY-MM-DD HH:MM' time: {s:?}"))?;
    zone.from_local_datetime(&naive)
        .earliest()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| format!("{column} does not exist in the local time zone: {s:?}"))
}

fn content_hash(fields: &[String], occurrence: usize) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for f in fields {
        feed(f.as_bytes());
        feed(&[0x1f]);
    }
    feed(&(occurrence as u64).to_le_bytes());
    format!("{hash:016x}")
}
