//! `engine.reminders.claim` and `engine.reminders.settle`: the connected core asks which reminders are due and
//! where they go, and says what became of them (D142-3). Nobody else may ask.
use super::{decode, encode, rechecked, Connection, Shared, WireError};
use crate::{
    contract::{AgentContext, AgentId, JobName, TurnOrigin},
    jobs::{
        authority::{unbound, JobAuthority},
        reminder_delivery::Outcome,
    },
};
use serde_json::{json, Value};

impl Shared {
    pub(super) fn claim_reminders(
        &self,
        connection: &Connection,
        params: &Value,
    ) -> Result<Value, WireError> {
        self.live_core_instance(connection)?;
        let process = self.process.as_ref().ok_or_else(WireError::not_available)?;
        let agent: AgentId = decode(&params["agentId"])?;
        let channels: Vec<String> = decode(&params["channels"])?;
        let (mut deliveries, mut questions) = (Vec::new(), Vec::new());
        let mut failed = None;
        if process.host_delivers_reminders(&agent, &channels) {
            for person in self.reminded(connection, &agent)? {
                match process.claim_reminders(&person, &channels, &connection.cancel) {
                    Ok(due) => deliveries.extend(due),
                    Err(error) => failed = Some(error),
                }
                questions.extend(process.reminder_questions(&person, &channels));
            }
        }
        // What one person's store refused keeps nothing from the others: it is reserved for them already.
        match failed {
            Some(error) if deliveries.is_empty() && questions.is_empty() => Err(error.into()),
            _ => Ok(json!({"deliveries":deliveries,"questions":questions})),
        }
    }

    pub(super) fn settle_reminder(
        &self,
        connection: &Connection,
        params: &Value,
    ) -> Result<Value, WireError> {
        self.live_core_instance(connection)?;
        let process = self.process.as_ref().ok_or_else(WireError::not_available)?;
        let agent: AgentId = decode(&params["agentId"])?;
        let id: uuid::Uuid = decode(&params["id"])?;
        let attempt = params["attempt"].as_i64();
        let attempt = attempt.ok_or_else(WireError::invalid_params)?;
        let outcome = match params["outcome"].as_str() {
            Some("delivered") => Outcome::Delivered,
            Some("refused") => Outcome::Refused,
            Some("unknown") => Outcome::Unknown,
            _ => return Err(WireError::invalid_params()),
        };
        let people = self.reminded(connection, &agent)?;
        let person = people.iter().find(|person| {
            serde_json::to_value(&person.caller().0.user).is_ok_and(|user| user == params["user"])
        });
        let person = person.ok_or_else(unbound)?;
        let id = id.to_string();
        Ok(process.settle_reminder(person, &id, attempt, outcome, &connection.cancel)?)
    }

    /// The people of an agent whose reminders may be read unattended: those of the `reminder-dispatch` job.
    fn reminded(
        &self,
        connection: &Connection,
        agent: &AgentId,
    ) -> Result<Vec<JobAuthority>, WireError> {
        let job = JobName::ReminderDispatch;
        let host = self
            .job_host
            .as_ref()
            .ok_or_else(WireError::not_available)?;
        let people = host
            .job_principals(agent, job, false, &connection.cancel)
            .map_err(|_| unbound())?;
        let mut authorities = Vec::new();
        for principal in people.unwrap_or_default() {
            let authority = JobAuthority::from_host(
                host.as_ref(),
                job,
                agent,
                principal.clone(),
                AgentContext {
                    background: true,
                    job_id: Some(job.to_string()),
                    origin: TurnOrigin::Cron,
                    parent_run_id: None,
                },
                crate::context::RouteVocabulary::shared(),
            )?;
            authorities.push(rechecked(authority, host, agent, job, encode(principal)?));
        }
        Ok(authorities)
    }
}
