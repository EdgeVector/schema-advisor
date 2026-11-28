mod plan;
mod recommend;

use clap::{Parser, Subcommand};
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

#[derive(Subcommand)]
enum Command {
    /// Review a LastDB app manifest or a standalone draft.
    Review {
        /// Path to JSON, or - for standard input.
        input: String,
        /// Print structured findings.
        #[arg(long)]
        json: bool,
    },
    /// Plan keys for a draft and print the declaration and app-side key mapping.
    Plan {
        /// Path to a standalone schema draft, or - for standard input.
        input: String,
        /// Stable, unique string field to use as the primary hash.
        #[arg(long, value_name = "FIELD")]
        id: String,
        /// Name and fields for a query ordered within one hash. Repeat for multiple queries.
        #[arg(long, num_args = 3, value_names = ["NAME", "HASH_FIELD", "RANGE_FIELD"])]
        ordered: Vec<String>,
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

fn review(input: &Value, machine_readable: bool) -> Result<(), Box<dyn Error>> {
    let doc = input.as_object().ok_or("expected a JSON object")?;
    let schemas = match doc.get("schemas") {
        Some(value) => value
            .as_array()
            .ok_or("schemas must be an array")?
            .as_slice(),
        None => std::slice::from_ref(input),
    };
    let state = SchemaServiceState::from_builtin()?;
    let app_id = doc.get("app_id").and_then(Value::as_str);
    let mut reports = Vec::new();
    for schema in schemas {
        let name = schema
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Draft");
        let advice = state.schema_advice(&SchemaAdviceRequest {
            app_id: app_id.map(str::to_owned),
            schema: schema.clone(),
        })?;
        let findings = advice
            .findings
            .into_iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()?;
        if machine_readable {
            reports.push(json!({ "schema": name, "findings": findings }));
        } else {
            println!("{name}");
            if findings.is_empty() {
                println!("  No findings.");
            }
            for message in findings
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

fn main() -> Result<(), Box<dyn Error>> {
    match Cli::parse().command {
        Command::Review { input, json } => review(&read_input(&input)?, json),
        Command::Plan { input, id, ordered } => {
            let proposal = plan::schema(&read_input(&input)?, &id, &ordered)?;
            println!("{}", serde_json::to_string_pretty(&proposal)?);
            Ok(())
        }
        Command::Recommend {
            input,
            queries,
            primary,
        } => {
            if input == "-" && queries == "-" {
                return Err(
                    "supply either the draft or the queries on standard input, not both".into(),
                );
            }
            let recommendation = recommend::schema(
                &read_input(&input)?,
                &read_input(&queries)?,
                primary.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&recommendation)?);
            Ok(())
        }
    }
}
