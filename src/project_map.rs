use crate::contract::{
    ensure_signing_actor, has_cap, resolve_actor, short_oid, write_and_commit_file,
};
use crate::matching;
use crate::model::*;
use crate::validate::State;
use anyhow::{Context, Result, bail};
use std::fs;
use std::path::Path;

pub struct AddOptions {
    pub from: String,
    pub to: String,
    pub relation_type: String,
    pub rationale: String,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub struct ApproveOptions {
    pub relation_id: String,
    pub reject: bool,
    pub as_participant: Option<String>,
    pub no_sign: bool,
}

pub fn add(root: &Path, state: &State, options: AddOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    let relation = Relation {
        relation_id: format!("rel_{}", ulid::Ulid::new()),
        from: parse_resource(&options.from)?,
        to: parse_resource(&options.to)?,
        kind: parse_relation_type(&options.relation_type)?,
        rationale: options.rationale,
        created_by: actor.participant_id.clone(),
        status: RelationStatus::Proposed,
        approved_by: None,
    };

    let mut map = state.map.clone();
    map.relations.push(relation.clone());
    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }
    let oid = write_map(
        root,
        &map,
        &format!("rtgit: propose relation {}", relation.relation_id),
        !options.no_sign,
    )?;
    println!(
        "Proposed relation {} ({})",
        relation.relation_id,
        short_oid(&oid)
    );
    Ok(())
}

pub fn approve(root: &Path, state: &State, options: ApproveOptions) -> Result<()> {
    let actor = resolve_actor(state, root, options.as_participant.as_deref())?;
    if actor.kind != ParticipantType::Human {
        bail!("only human participants may approve or reject relations");
    }
    if !has_cap(actor, "map.approve") {
        bail!("participant {} lacks map.approve", actor.participant_id);
    }

    let mut map = state.map.clone();
    let relation = map
        .relations
        .iter_mut()
        .find(|relation| relation.relation_id == options.relation_id)
        .with_context(|| format!("relation {} is not present", options.relation_id))?;
    let target = if options.reject {
        RelationStatus::Rejected
    } else {
        RelationStatus::Approved
    };
    relation.status = target;
    relation.approved_by = if options.reject {
        None
    } else {
        Some(actor.participant_id.clone())
    };

    if !options.no_sign {
        ensure_signing_actor(root, actor)?;
    }
    let verb = if options.reject { "reject" } else { "approve" };
    let oid = write_map(
        root,
        &map,
        &format!("rtgit: {verb} relation {}", options.relation_id),
        !options.no_sign,
    )?;
    println!(
        "{} relation {} ({})",
        if options.reject {
            "Rejected"
        } else {
            "Approved"
        },
        options.relation_id,
        short_oid(&oid)
    );
    Ok(())
}

pub fn list(state: &State, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(&state.map)?);
        return Ok(());
    }
    if state.map.relations.is_empty() {
        println!("(no relations)");
        return Ok(());
    }
    for relation in &state.map.relations {
        println!(
            "{}  {}  {} -> {}  [{}]",
            relation.relation_id,
            relation_type_name(relation.kind),
            matching::resource_label(&relation.from),
            matching::resource_label(&relation.to),
            relation_status_name(relation.status)
        );
        if let Some(approved_by) = &relation.approved_by {
            println!("    approved by {approved_by}");
        }
    }
    Ok(())
}

fn write_map(root: &Path, map: &ProjectMap, message: &str, sign: bool) -> Result<String> {
    let relative = ".rtgit/project-map.json";
    let previous = fs::read(root.join(relative)).context("reading project-map.json")?;
    let mut text = serde_json::to_string_pretty(map)?;
    text.push('\n');
    write_and_commit_file(
        root,
        relative,
        text.as_bytes(),
        Some(&previous),
        message,
        sign,
    )
}

fn parse_resource(spec: &str) -> Result<Resource> {
    let (kind, value) = spec
        .split_once(':')
        .with_context(|| format!("resource '{spec}' must be type:value"))?;
    if value.is_empty() {
        bail!("resource '{spec}' has an empty value");
    }
    match kind {
        "file" => {
            matching::validate_path(value).map_err(|error| anyhow::anyhow!(error))?;
            Ok(Resource::File {
                path: value.to_string(),
            })
        }
        "directory" => {
            matching::validate_path(value).map_err(|error| anyhow::anyhow!(error))?;
            Ok(Resource::Directory {
                path: value.to_string(),
            })
        }
        "file_glob" => {
            matching::validate_glob(value).map_err(|error| anyhow::anyhow!(error))?;
            Ok(Resource::FileGlob {
                pattern: value.to_string(),
            })
        }
        "symbol" => Ok(Resource::Symbol {
            name: value.to_string(),
        }),
        "module" => Ok(Resource::Module {
            name: value.to_string(),
        }),
        "interface" => Ok(Resource::Interface {
            name: value.to_string(),
        }),
        "custom" => Ok(Resource::Custom {
            name: value.to_string(),
        }),
        other => bail!(
            "unknown resource type '{other}'; expected file, directory, file_glob, symbol, module, interface, or custom"
        ),
    }
}

fn parse_relation_type(value: &str) -> Result<RelationType> {
    match value {
        "depends_on" => Ok(RelationType::DependsOn),
        "implements" => Ok(RelationType::Implements),
        "exposes" => Ok(RelationType::Exposes),
        "consumes" => Ok(RelationType::Consumes),
        "owns" => Ok(RelationType::Owns),
        "tests" => Ok(RelationType::Tests),
        "documents" => Ok(RelationType::Documents),
        "related_to" => Ok(RelationType::RelatedTo),
        other => bail!("unknown relation type '{other}'"),
    }
}

fn relation_type_name(kind: RelationType) -> &'static str {
    match kind {
        RelationType::DependsOn => "depends_on",
        RelationType::Implements => "implements",
        RelationType::Exposes => "exposes",
        RelationType::Consumes => "consumes",
        RelationType::Owns => "owns",
        RelationType::Tests => "tests",
        RelationType::Documents => "documents",
        RelationType::RelatedTo => "related_to",
    }
}

fn relation_status_name(status: RelationStatus) -> &'static str {
    match status {
        RelationStatus::Proposed => "proposed",
        RelationStatus::Approved => "approved",
        RelationStatus::Rejected => "rejected",
    }
}
