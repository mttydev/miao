use crate::{
    approval::now_ms,
    protocol::{Admission, Delivery, Error, Input as Prompt},
    store::{admit_input, append, Store},
    tools::ToolError,
};
use chrono::{DateTime, Local};
use croner::Cron;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::str::FromStr;

pub const LIFETIME_MS: u64 = 7 * 24 * 60 * 60 * 1000;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub prompt: String,
    pub cron: String,
    #[serde(default = "yes")]
    pub recurring: bool,
    #[serde(default = "queue")]
    pub delivery: Delivery,
}
fn yes() -> bool {
    true
}
fn queue() -> Delivery {
    Delivery::Queue
}
impl Input {
    pub fn parse(value: Value) -> Result<Self, ToolError> {
        let mut input: Self = serde_json::from_value(value).map_err(|_| ToolError::InvalidInput)?;
        if input.prompt.trim().is_empty()
            || input.prompt.len() > 8192
            || input.cron.len() > 256
            || input.cron.split_whitespace().count() != 5
            || !input.cron.bytes().all(|byte| {
                byte.is_ascii_digit() || matches!(byte, b'*' | b',' | b'-' | b'/' | b' ' | b'\t')
            })
        {
            return Err(ToolError::InvalidInput);
        }
        input.cron = input.cron.split_whitespace().collect::<Vec<_>>().join(" ");
        input.pattern()?;
        Ok(input)
    }
    pub fn pattern(&self) -> Result<Cron, ToolError> {
        Cron::from_str(&self.cron).map_err(|_| ToolError::InvalidInput)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selector {
    pub id: String,
}
impl Selector {
    pub fn parse(value: Value) -> Result<Self, ToolError> {
        let selector: Self = serde_json::from_value(value).map_err(|_| ToolError::InvalidInput)?;
        if selector.id.is_empty()
            || selector.id.len() > 64
            || !selector
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(ToolError::InvalidInput);
        }
        Ok(selector)
    }
}
/// A partial edit of an existing schedule: fields left absent keep their
/// scheduled value, and the id stays stable so the fired/skipped history
/// keeps its owner. The merged result is validated as a whole `Input`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: String,
    pub prompt: Option<String>,
    pub cron: Option<String>,
    pub recurring: Option<bool>,
    pub delivery: Option<Delivery>,
}
impl Change {
    pub fn parse(value: Value) -> Result<Self, ToolError> {
        let change: Self = serde_json::from_value(value).map_err(|_| ToolError::InvalidInput)?;
        let changed = [
            change.prompt.is_some(),
            change.cron.is_some(),
            change.recurring.is_some(),
            change.delivery.is_some(),
        ]
        .iter()
        .filter(|present| **present)
        .count();
        if change.id.is_empty()
            || change.id.len() > 64
            || !change
                .id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            || changed == 0
            || change
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.trim().is_empty() || prompt.len() > 8192)
            || change
                .cron
                .as_ref()
                .is_some_and(|cron| cron.is_empty() || cron.len() > 256)
        {
            return Err(ToolError::InvalidInput);
        }
        Ok(change)
    }
}
/// Calendar search is off the Tokio worker; the returned occurrence is still
/// bounded by the process-owned seven-day lifetime before admission is possible.
pub(crate) async fn next(
    pattern: String,
    after: DateTime<Local>,
) -> Result<DateTime<Local>, Error> {
    tokio::task::spawn_blocking(move || {
        Cron::from_str(&pattern)
            .map_err(|_| Error::Invalid("invalid cron pattern".into()))?
            .find_next_occurrence(&after, false)
            .map_err(|_| Error::Invalid("cron has no next occurrence".into()))
    })
    .await
    .map_err(|_| Error::Invalid("cron calendar worker failed".into()))?
}
/// The process's IANA zone name, recorded on schedules so a row can display
/// the zone its occurrences were computed in. `chrono::Local` already does
/// the math in this zone; the label is display-only.
pub(crate) fn timezone_label() -> String {
    iana_time_zone::get_timezone().unwrap_or_else(|_| "system_local".into())
}
impl Store {
    pub(crate) async fn create_cron(
        &self,
        session: &str,
        run: &str,
        call: &str,
        location: &str,
        input: Input,
        window: std::ops::Range<u64>,
    ) -> Result<Value, Error> {
        if window.start >= window.end || window.end.saturating_sub(now_ms()) > LIFETIME_MS {
            return Err(Error::Invalid(
                "cron has no occurrence within its lifetime".into(),
            ));
        }
        let (session, run, call, location) = (
            session.to_owned(),
            run.to_owned(),
            call.to_owned(),
            location.to_owned(),
        );
        let input = serde_json::to_value(input)?;
        self.call(move|conn|{
            let tx=crate::store::write_tx(conn)?;let key=format!("{run}/{call}");
            let previous:Option<String>=tx.query_row("SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.scheduled' AND json_extract(data,'$.request_key')=?2 ORDER BY seq DESC LIMIT 1",params![session,key],|row|row.get(0)).optional()?;
            if let Some(previous)=previous {
                let mut previous:Value=serde_json::from_str(&previous)?;
                if previous["input"]!=input||previous["location"]!=location{return Err(Error::Conflict);}
                let id=previous["cron_id"].as_str().ok_or_else(||Error::Invalid("cron id missing".into()))?;
                if let Some(resolved)=resolution(&tx,&session,id)?{previous["state"]=resolved["state"].clone();}
                previous["duplicate"]=json!(true);return Ok(previous);
            }
            let original:Option<String>=tx.query_row("SELECT t.input FROM engine_tool t JOIN engine_run r ON r.id=t.run_id WHERE t.id=?1 AND t.name='cron_create' AND t.state='dispatched' AND r.session_id=?2 AND r.state='running'",params![key,session],|row|row.get(0)).optional()?;
            let original:Value=serde_json::from_str(&original.ok_or_else(||Error::Invalid("cron requires its dispatched intent".into()))?)?;
            if serde_json::to_value(Input::parse(original["input"].clone()).map_err(|_|Error::Invalid("invalid cron intent".into()))?)?!=input{return Err(Error::Conflict);}
            let data=json!({"cron_id":uuid::Uuid::new_v4().to_string(),"request_key":key,"location":location,"input":input,"first_occurrence_ms":window.start,"expires_at_ms":window.end,"timezone":timezone_label(),"state":"scheduled"});
            append(&tx,&session,"cron.scheduled",data.clone())?;tx.commit()?;Ok(data)
        }).await
    }
    /// Schedule a durable cron directly for an operator (Desktop/CLI/MCP) on an
    /// initialized Session. Uses the same event stream and restart adoption as
    /// tool-created schedules.
    pub(crate) async fn create_operator_cron(
        &self,
        session: &str,
        location: &str,
        name: Option<String>,
        input: Input,
        window: std::ops::Range<u64>,
    ) -> Result<Value, Error> {
        if window.start >= window.end || window.end.saturating_sub(now_ms()) > LIFETIME_MS {
            return Err(Error::Invalid(
                "cron has no occurrence within its lifetime".into(),
            ));
        }
        let (session, location) = (session.to_owned(), location.to_owned());
        let name = name
            .map(|raw| raw.trim().to_owned())
            .filter(|trimmed| !trimmed.is_empty());
        let input = serde_json::to_value(input)?;
        self.call(move |conn| {
            let tx = crate::store::write_tx(conn)?;
            let initialized: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='session.initialized')",
                params![session],
                |row| row.get(0),
            )?;
            if !initialized {
                return Err(Error::Invalid("Session not found".into()));
            }
            let id = uuid::Uuid::new_v4().to_string();
            let mut data = json!({
                "cron_id": id,
                "request_key": format!("operator/{id}"),
                "source": "operator",
                "location": location,
                "input": input,
                "first_occurrence_ms": window.start,
                "expires_at_ms": window.end,
                "timezone": timezone_label(),
                "state": "scheduled"
            });
            if let Some(name) = name {
                data["name"] = json!(name);
            }
            append(&tx, &session, "cron.scheduled", data.clone())?;
            tx.commit()?;
            Ok(data)
        })
        .await
    }
    /// An edit appends one `cron.updated` overlay and re-anchors the next
    /// occurrence in the same transaction. The id, its request key, and the
    /// fired/skipped history keep pointing at the same schedule; only the
    /// definition every reader overlays moves.
    pub(crate) async fn edit_cron(
        &self,
        session: &str,
        id: &str,
        input: Input,
        window: std::ops::Range<u64>,
    ) -> Result<(), Error> {
        if window.start >= window.end || window.end.saturating_sub(now_ms()) > LIFETIME_MS {
            return Err(Error::Invalid(
                "cron has no occurrence within its lifetime".into(),
            ));
        }
        let (session, id) = (session.to_owned(), id.to_owned());
        let input = serde_json::to_value(input)?;
        self.call(move|conn|{
            let tx=crate::store::write_tx(conn)?;
            if resolution(&tx,&session,&id)?.is_some(){return Err(Error::Conflict);}
            let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='cron.scheduled' AND json_extract(data,'$.cron_id')=?2)",params![session,id],|row|row.get(0))?;
            if !exists{return Err(Error::Invalid("cron not found in this Session".into()));}
            append(&tx,&session,"cron.updated",json!({"cron_id":id,"input":input,"first_occurrence_ms":window.start,"expires_at_ms":window.end,"timezone":timezone_label()}))?;
            append(&tx,&session,"cron.next",json!({"cron_id":id,"next_occurrence_ms":window.start,"advanced_after_ms":now_ms()}))?;
            tx.commit()?;Ok(())
        }).await
    }
    /// Every occurrence has a stable input ID. Pending occurrences coalesce;
    /// skipped ticks remain auditable and do not accumulate an unbounded inbox.
    pub(crate) async fn fire_cron(
        &self,
        session: &str,
        id: &str,
        occurrence: u64,
    ) -> Result<Option<Admission>, Error> {
        let (session, id) = (session.to_owned(), id.to_owned());
        self.call(move|conn|{
            let tx=crate::store::write_tx(conn)?;
            if resolution(&tx,&session,&id)?.is_some(){return Ok(None);}
            let original:Option<String>=tx.query_row("SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.scheduled' AND json_extract(data,'$.cron_id')=?2 ORDER BY seq DESC LIMIT 1",params![session,id],|row|row.get(0)).optional()?;
            let mut original:Value=serde_json::from_str(&original.ok_or_else(||Error::Invalid("cron not found in this Session".into()))?)?;
            overlay(&tx,&session,&id,&mut original)?;
            if occurrence<original["first_occurrence_ms"].as_u64().unwrap_or(u64::MAX)||occurrence>=original["expires_at_ms"].as_u64().unwrap_or(0){
                // A loop racing an edit arms the old occurrence against the
                // edited window; skipping instead of failing keeps the
                // schedule alive for the swap that follows.
                return Ok(None);
            }
            let seen:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind IN ('cron.fired','cron.skipped') AND json_extract(data,'$.cron_id')=?2 AND json_extract(data,'$.occurrence_ms')=?3)",params![session,id,occurrence],|row|row.get(0))?;
            if seen{return Ok(None);}
            let pending:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_input WHERE session_id=?1 AND state='pending' AND id GLOB ?2)",params![session,format!("cron/{id}/*")],|row|row.get(0))?;
            if pending{append(&tx,&session,"cron.skipped",json!({"cron_id":id,"occurrence_ms":occurrence,"reason":"prior_input_pending"}))?;tx.commit()?;return Ok(None);}
            let input=Input::parse(original["input"].clone()).map_err(|_|Error::Invalid("invalid cron input".into()))?;
            let prompt=Prompt{agent_references:Default::default(),command:None,session_id:session.clone(),input_id:format!("cron/{id}/{occurrence}"),prompt:input.prompt,delivery:input.delivery};
            let location=original["location"].as_str().ok_or_else(||Error::Invalid("cron Location missing".into()))?;
            let admitted=admit_input(&tx,&prompt,Some(location),&[])?;
            append(&tx,&session,"cron.fired",json!({"cron_id":id,"occurrence_ms":occurrence,"input_id":admitted.input_id,"admitted_seq":admitted.admitted_seq}))?;
            if !input.recurring{append(&tx,&session,"cron.resolved",json!({"cron_id":id,"state":"completed"}))?;}
            tx.commit()?;Ok(Some(admitted))
        }).await
    }
    pub(crate) async fn close_cron(
        &self,
        session: &str,
        id: &str,
        state: &str,
    ) -> Result<bool, Error> {
        if !["cancelled", "expired", "interrupted", "failed"].contains(&state) {
            return Err(Error::Invalid("invalid cron terminal state".into()));
        }
        let (session, id, state) = (session.to_owned(), id.to_owned(), state.to_owned());
        self.call(move|conn|{
            let tx=crate::store::write_tx(conn)?;
            if resolution(&tx,&session,&id)?.is_some(){return Ok(false);}
            let exists:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='cron.scheduled' AND json_extract(data,'$.cron_id')=?2)",params![session,id],|row|row.get(0))?;
            if !exists{return Ok(false);}
            append(&tx,&session,"cron.resolved",json!({"cron_id":id,"state":state}))?;tx.commit()?;Ok(true)
        }).await
    }
    pub async fn crons(&self, session: &str) -> Result<Vec<Value>, Error> {
        let session = session.to_owned();
        self.call(move |conn| {
            let mut stmt = conn.prepare(
                "SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.scheduled' ORDER BY seq DESC LIMIT 100",
            )?;
            let rows = stmt.query_map([&session], |row| row.get::<_, String>(0))?;
            rows.map(|row| project_cron_row(conn, &session, &row?))
                .collect()
        })
        .await
    }
    /// List durable crons across all Sessions in this store, optionally scoped
    /// to one workspace location.
    pub async fn all_crons(&self, location: Option<&str>) -> Result<Vec<Value>, Error> {
        let location = location
            .map(str::trim)
            .filter(|loc| !loc.is_empty())
            .map(str::to_owned);
        self.call(move |conn| {
            let pairs = match &location {
                Some(loc) => {
                    let mut stmt = conn.prepare(
                        "SELECT session_id, data FROM engine_event WHERE kind='cron.scheduled' AND json_extract(data,'$.location')=?1 ORDER BY seq DESC LIMIT 200",
                    )?;
                    let rows = stmt.query_map([loc], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                }
                None => {
                    let mut stmt = conn.prepare(
                        "SELECT session_id, data FROM engine_event WHERE kind='cron.scheduled' ORDER BY seq DESC LIMIT 200",
                    )?;
                    let rows = stmt.query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?;
                    rows.collect::<Result<Vec<_>, _>>()?
                }
            };
            pairs
                .into_iter()
                .map(|(session, raw)| project_cron_row(conn, &session, &raw))
                .collect()
        })
        .await
    }
    /// Restart adoption mirrors wakeups: non-terminal `cron.adopted` keeps
    /// resolution open so the re-armed loop still fires occurrences.
    pub async fn adopt_crons(
        &self,
    ) -> Result<Vec<(String, String, String, bool, u64, u64)>, Error> {
        self.call(move|conn|{
            let tx=crate::store::write_tx(conn)?;
            let crons={let mut stmt=tx.prepare("SELECT q.session_id,q.data FROM engine_event q WHERE q.kind='cron.scheduled' AND NOT EXISTS(SELECT 1 FROM engine_event r WHERE r.session_id=q.session_id AND r.kind='cron.resolved' AND json_extract(r.data,'$.cron_id')=json_extract(q.data,'$.cron_id')) LIMIT 65")?;let rows=stmt.query_map([],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)))?;rows.collect::<Result<Vec<_>,_>>()?};
            if crons.len()>64{return Err(Error::Invalid("cron recovery budget exceeded".into()));}
            let mut rearm=Vec::new();
            for (session,data) in crons{
                let mut data:Value=serde_json::from_str(&data)?;
                let id=data["cron_id"].as_str().ok_or_else(||Error::Invalid("cron id missing".into()))?.to_owned();
                overlay(&tx,&session,&id,&mut data)?;
                let adopted:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM engine_event WHERE session_id=?1 AND kind='cron.adopted' AND json_extract(data,'$.cron_id')=?2)",params![&session,&id],|row|row.get(0))?;
                if !adopted{append(&tx,&session,"cron.adopted",json!({"cron_id":id,"recovered":true}))?;}
                rearm.push((
                    session,
                    id,
                    data["input"]["cron"].as_str().unwrap_or_default().to_owned(),
                    data["input"]["recurring"].as_bool().unwrap_or(true),
                    data["first_occurrence_ms"].as_u64().unwrap_or(0),
                    data["expires_at_ms"].as_u64().unwrap_or(0),
                ));
            }
            tx.commit()?;Ok(rearm)
        }).await
    }
    /// The re-armed definitions, one tuple per recovered schedule: the
    /// Session, the cron id, the overlaid pattern, whether it recurs, and the
    /// first occurrence and expiry the next loop should honour.
    pub async fn recover_crons(
        &self,
    ) -> Result<Vec<(String, String, String, bool, u64, u64)>, Error> {
        self.adopt_crons().await
    }
}
fn project_cron_row(conn: &Connection, session: &str, raw: &str) -> Result<Value, Error> {
    let mut data: Value = serde_json::from_str(raw)?;
    let id = data["cron_id"]
        .as_str()
        .ok_or_else(|| Error::Invalid("cron id missing".into()))?
        .to_owned();
    overlay(conn, session, &id, &mut data)?;
    // Display fields a row projects for its owner: the expression
    // (both spellings a client reads), the owning Session, and
    // the zone the occurrences were computed in.
    data["cron"] = data["input"]["cron"].clone();
    data["pattern"] = data["input"]["cron"].clone();
    data["session_id"] = json!(session);
    if data.get("source").is_none() {
        data["source"] = json!("agent");
    }
    let next: Option<String> = conn
        .query_row(
            "SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.next' AND json_extract(data,'$.cron_id')=?2 ORDER BY seq DESC LIMIT 1",
            params![session, id],
            |row| row.get(0),
        )
        .optional()?;
    let counts: (u64, u64) = conn.query_row(
        "SELECT COALESCE(sum(kind='cron.fired'),0),COALESCE(sum(kind='cron.skipped'),0) FROM engine_event WHERE session_id=?1 AND kind IN ('cron.fired','cron.skipped') AND json_extract(data,'$.cron_id')=?2",
        params![session, id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let resolved = resolution(conn, session, &id)?;
    data["fired_count"] = json!(counts.0);
    data["skipped_count"] = json!(counts.1);
    data["next_occurrence_ms"] = next
        .map(|value| serde_json::from_str::<Value>(&value))
        .transpose()?
        .map(|value| value["next_occurrence_ms"].clone())
        .unwrap_or_else(|| data["first_occurrence_ms"].clone());
    if let Some(resolved) = resolved {
        data["state"] = resolved["state"].clone();
        data["next_occurrence_ms"] = Value::Null;
    }
    Ok(data)
}
/// Every reader of a schedule definition — a fired occurrence, a list row, a
/// snapshot row, a restart re-arm — overlays the latest `cron.updated` first,
/// so one edit moves the definition for all of them at once.
fn overlay(conn: &Connection, session: &str, id: &str, data: &mut Value) -> Result<(), Error> {
    let updated: Option<String> = conn
        .query_row(
            "SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.updated' AND json_extract(data,'$.cron_id')=?2 ORDER BY seq DESC LIMIT 1",
            params![session, id],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(updated) = updated {
        let updated: Value = serde_json::from_str(&updated)?;
        for field in ["input", "first_occurrence_ms", "expires_at_ms", "timezone"] {
            data[field] = updated[field].clone();
        }
    }
    Ok(())
}
fn resolution(conn: &Connection, session: &str, id: &str) -> Result<Option<Value>, Error> {
    let data:Option<String>=conn.query_row("SELECT data FROM engine_event WHERE session_id=?1 AND kind='cron.resolved' AND json_extract(data,'$.cron_id')=?2 ORDER BY seq DESC LIMIT 1",params![session,id],|row|row.get(0)).optional()?;
    data.map(|data| serde_json::from_str(&data).map_err(Error::from))
        .transpose()
}
pub(crate) fn pending(conn: &Connection, session: &str) -> Result<Vec<Value>, Error> {
    let mut stmt=conn.prepare("SELECT q.data FROM engine_event q WHERE q.session_id=?1 AND q.kind='cron.scheduled' AND NOT EXISTS(SELECT 1 FROM engine_event r WHERE r.session_id=q.session_id AND r.kind='cron.resolved' AND json_extract(r.data,'$.cron_id')=json_extract(q.data,'$.cron_id')) ORDER BY q.seq DESC LIMIT 65")?;
    let rows = stmt.query_map([session], |row| row.get::<_, String>(0))?;
    let pending = rows
        .map(|row| {
            let mut data: Value = serde_json::from_str(&row?)?;
            let id = data["cron_id"]
                .as_str()
                .ok_or_else(|| Error::Invalid("cron id missing".into()))?
                .to_owned();
            overlay(conn, session, &id, &mut data)?;
            Ok(data)
        })
        .collect::<Result<Vec<Value>, Error>>()?;
    if pending.len() > 64 {
        return Err(Error::Invalid("pending cron budget exceeded".into()));
    }
    Ok(pending)
}
