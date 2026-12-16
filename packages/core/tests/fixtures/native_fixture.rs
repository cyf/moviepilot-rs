use moviepilot_core::{
    accounts::Accounts,
    db::{insert_event, record_payload, Database},
    models::WorkflowEventKind,
};
use serde::Deserialize;
use serde_json::Value;
use std::{fs, io, path::PathBuf};

#[derive(Deserialize)]
struct FixtureEvent {
    id: String,
    kind: WorkflowEventKind,
    subject: String,
    title: String,
    payload: Value,
}

#[derive(Deserialize)]
struct Fixture {
    documents: Vec<(String, String, Value)>,
    #[serde(default)]
    events: Vec<FixtureEvent>,
    #[serde(default)]
    claims: Vec<String>,
    #[serde(default)]
    deletions: Vec<(String, String)>,
    #[serde(default)]
    absent: Vec<(String, String)>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let profile = PathBuf::from(
        std::env::var_os("MOVIEPILOT_NATIVE_FIXTURE_PROFILE")
            .ok_or("Missing native fixture profile")?,
    );
    if !profile.is_absolute() {
        return Err("Expected an absolute temporary profile directory".into());
    }
    let profile = profile.canonicalize()?;
    if !profile.starts_with(std::env::temp_dir().canonicalize()?) {
        return Err("Expected a profile under the temporary directory".into());
    }
    let marker = profile.join(".native-smoke-fixture");
    if profile.read_dir()?.next().is_none() {
        fs::File::options()
            .write(true)
            .create_new(true)
            .open(&marker)?;
    } else if !marker
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_file())
    {
        return Err("Expected a profile created for native smoke tests".into());
    }
    let initialize = std::env::args().nth(1).as_deref() == Some("--initialize");
    let fixture = if initialize {
        None
    } else {
        Some(serde_json::from_reader::<_, Fixture>(io::stdin().lock())?)
    };
    let database = Database::open(&profile.join("moviepilot.db"))?;
    let Some(fixture) = fixture else {
        let password = uuid::Uuid::new_v4().to_string();
        Accounts::new(&database).initialize("fixture-owner", &password)?;
        database.persist()?;
        return Ok(());
    };
    for (collection, id) in fixture.deletions {
        database.delete(&collection, &id)?;
    }
    for (collection, id, value) in fixture.documents {
        database.put(&collection, &id, &value)?;
    }
    for event in fixture.events {
        database.write_once(|tx| {
            insert_event(tx, &event.id, event.kind, &event.subject, &event.title)?;
            record_payload(tx, &event.id, &event.payload)?;
            Ok(())
        })?;
    }
    for key in fixture.claims {
        database.claim(&key)?;
    }
    for (collection, fragment) in fixture.absent {
        if database
            .list::<Value>(&collection)?
            .iter()
            .any(|value| value.to_string().contains(&fragment))
        {
            return Err(format!("Unexpected fixture document in {collection}").into());
        }
    }
    database.persist()?;
    Ok(())
}
