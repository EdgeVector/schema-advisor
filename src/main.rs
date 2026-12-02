mod plan;
mod recommend;
mod registry;

use clap::{Args, Parser, Subcommand};
use registry::{print_rank, rank_json, Channel, Environment, RegistryClient};
use schema_service_core::{advice::SchemaAdviceRequest, SchemaServiceState};
use serde_json::{json, Value};
use std::{
    error::Error,
    fs,
    io::{self, Read},
    path::Path,
};

#[derive(Parser)]
#[command(version, about = "Review and plan LastDB app schemas")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args, Clone, Copy)]
struct RegistryArgs {
    /// Registry environment that hosts the signed rank file.
    #[arg(long, value_enum, default_value_t = Environment::Prod)]
    env: Environment,
    /// Registry channel for the signed rank file.
    #[arg(long, value_enum, default_value_t = Channel::Stable)]
    channel: Channel,
}

#[derive(Subcommand)]
enum Command {
    /// Review a LastDB app manifest or a standalone draft.
    Review {
        /// Path to JSON, or - for standard input.
        input: String,
        /// Print structured findings.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        registry: RegistryArgs,
    },
    /// Plan keys for a draft and print the declaration and app-side key mapping.
    Plan {
        /// Path to a standalone schema draft, or - for standard input.
        input: String,
        /// Stable, unique string field to use as the primary hash.
        #[arg(long, value_name = "FIELD")]
        id: String,
        /// Hash field and order_by field for an alternate key mark. Repeat for multiple marks.
        #[arg(long, num_args = 2, value_names = ["HASH_FIELD", "ORDER_BY_FIELD"])]
        ordered: Vec<String>,
        #[command(flatten)]
        registry: RegistryArgs,
    },
    /// Recommend a key layout for the queries a new schema needs.
    Recommend {
        /// Path to a standalone schema draft, or - for standard input.
        input: String,
        /// Path to a JSON array of query needs, or - for standard input.
        #[arg(long, value_name = "FILE")]
        queries: String,
        /// Choose a compatible query whose fields are stable and unique.
        #[arg(long, value_name = "QUERY")]
        primary: Option<String>,
        #[command(flatten)]
        registry: RegistryArgs,
    },
    /// Print the verified signed registry ranking for a channel.
    Rank {
        /// Print the verified rank document as JSON.
        #[arg(long)]
        json: bool,
        #[command(flatten)]
        registry: RegistryArgs,
    },
}

fn read_input(input: &str) -> Result<Value, Box<dyn Error>> {
    let bytes = if input == "-" {
        let mut bytes = Vec::new();
        io::stdin().read_to_end(&mut bytes)?;
        bytes
    } else {
        fs::read(Path::new(input))?
    };
    Ok(serde_json::from_slice(&bytes)?)
}

fn advise_schema(
    state: &SchemaServiceState,
    snapshot: &registry::RegistrySnapshot,
    app_id: Option<&str>,
    schema: &Value,
) -> Result<Value, Box<dyn Error>> {
    let request = SchemaAdviceRequest {
        app_id: app_id.map(str::to_owned),
        schema: schema.clone(),
    };
    let mut advice = state.schema_advice(&request)?;
    let canonical = state.canonical_field_names();
    let catalog = snapshot.catalog();
    advice.add_catalog_examples(&request, catalog, Some(&canonical));
    Ok(serde_json::to_value(advice.findings)?)
}

fn review(
    input: &Value,
    machine_readable: bool,
    registry: RegistryArgs,
) -> Result<(), Box<dyn Error>> {
    let doc = input.as_object().ok_or("expected a JSON object")?;
    let schemas = match doc.get("schemas") {
        Some(value) => value
            .as_array()
            .ok_or("schemas must be an array")?
            .as_slice(),
        None => std::slice::from_ref(input),
    };
    let state = SchemaServiceState::from_builtin()?;
    let snapshot = RegistryClient::new(registry.env, registry.channel).load_snapshot()?;
    let app_id = doc.get("app_id").and_then(Value::as_str);
    let mut reports = Vec::new();
    for schema in schemas {
        let name = schema
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Draft");
        let findings = advise_schema(&state, &snapshot, app_id, schema)?;
        if machine_readable {
            reports.push(json!({ "schema": name, "findings": findings }));
        } else {
            println!("{name}");
            let Some(items) = findings.as_array() else {
                println!("  No findings.");
                continue;
            };
            if items.is_empty() {
                println!("  No findings.");
            }
            for message in items
                .iter()
                .filter_map(|finding| finding["message"].as_str())
            {
                println!("  {message}");
            }
        }
    }
    if machine_readable {
        println!("{}", serde_json::to_string_pretty(&reports)?);
    } else if schemas.is_empty() {
        println!("This app declares no schemas.");
    }
    Ok(())
}

fn findings_for_draft(draft: &Value, registry: RegistryArgs) -> Result<Value, Box<dyn Error>> {
    let state = SchemaServiceState::from_builtin()?;
    let snapshot = RegistryClient::new(registry.env, registry.channel).load_snapshot()?;
    advise_schema(&state, &snapshot, None, draft)
}

fn main() -> Result<(), Box<dyn Error>> {
    match Cli::parse().command {
        Command::Review {
            input,
            json,
            registry,
        } => review(&read_input(&input)?, json, registry),
        Command::Plan {
            input,
            id,
            ordered,
            registry,
        } => {
            let draft = read_input(&input)?;
            let mut proposal = plan::schema(&draft, &id, &ordered)?;
            let findings = findings_for_draft(&draft, registry)?;
            if let Some(object) = proposal.as_object_mut() {
                object.insert("findings".into(), findings);
            }
            println!("{}", serde_json::to_string_pretty(&proposal)?);
            Ok(())
        }
        Command::Recommend {
            input,
            queries,
            primary,
            registry,
        } => {
            if input == "-" && queries == "-" {
                return Err(
                    "supply either the draft or the queries on standard input, not both".into(),
                );
            }
            let draft = read_input(&input)?;
            let mut recommendation =
                recommend::schema(&draft, &read_input(&queries)?, primary.as_deref())?;
            let findings = findings_for_draft(&draft, registry)?;
            if let Some(object) = recommendation.as_object_mut() {
                object.insert("findings".into(), findings);
            }
            println!("{}", serde_json::to_string_pretty(&recommendation)?);
            Ok(())
        }
        Command::Rank { json, registry } => {
            let rank = RegistryClient::new(registry.env, registry.channel).load_rank()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rank_json(&rank)?)?);
            } else {
                print_rank(&rank);
            }
            Ok(())
        }
    }
}
