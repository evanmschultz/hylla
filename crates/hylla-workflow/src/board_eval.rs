//! Pure proposal evaluation, not authorization, persistence or command execution.
//!
//! The host must resolve a fresh, authorized card/binding/evidence view before calling,
//! then compare its version and pins atomically when committing. Supplied evidence and
//! blocker records are observations, not proof of their source or freshness. Effect
//! payloads remain opaque data: no returned intent grants execution authority.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::{
    BoardDeclaration, BoardEffect, BoardPredicate, CommandUnavailable, HookError, HookKindRegistry,
    HookRuntime, JsonShape, ValidationError, WorkflowDefinition, validate,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardCardInput {
    pub id: String,
    pub version: u64,
    pub column: String,
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardBindingInput {
    pub id: String,
    pub workflow_id: String,
    /// The definition's canonical-JSON xxHash64, not a runtime replay SHA-256 pin.
    pub definition_hash: u64,
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardBlockerInput {
    pub card_id: String,
    pub binding_id: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardEvidenceInput {
    pub node_id: String,
    pub snapshot: String,
}

/// Explicit hook data only. No completion flag or ambient capabilities are accepted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardEvaluationInput {
    pub card: BoardCardInput,
    pub bindings: Vec<BoardBindingInput>,
    pub binding_id: String,
    pub transition_id: String,
    pub blockers: Vec<BoardBlockerInput>,
    pub evidence: Vec<BoardEvidenceInput>,
}

/// An intent has neither a command id nor a queue/admission/success receipt.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "capability", rename_all = "snake_case")]
pub enum BoardEffectIntent {
    Command {
        id: String,
        payload: Value,
        status: BlockedStatus,
        reason: &'static str,
    },
    Publication {
        id: String,
        payload: Value,
        status: PendingStatus,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockedStatus {
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PendingStatus {
    Pending,
}

/// A proposed result only; `resolved` describes the selected binding's predicate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BoardEvaluation {
    pub card: BoardCardInput,
    pub bindings: Vec<BoardBindingInput>,
    pub resolved: bool,
    pub effects: Vec<BoardEffectIntent>,
}

#[derive(Debug, Error)]
pub enum BoardEvaluationError {
    #[error("invalid board context at {field}")]
    InvalidInput { field: String },
    #[error("definition {workflow_id:?} failed validation")]
    InvalidDefinition {
        workflow_id: String,
        violations: Vec<ValidationError>,
    },
    #[error("definition unavailable for binding {binding_id:?}")]
    DefinitionUnavailable { binding_id: String },
    #[error("definition pin mismatch for binding {binding_id:?}")]
    DefinitionPinMismatch { binding_id: String },
    #[error("binding {binding_id:?} unavailable")]
    BindingUnavailable { binding_id: String },
    #[error("transition {transition_id:?} unavailable")]
    TransitionUnavailable { transition_id: String },
    #[error("source coordinate {coordinate} mismatch for binding {binding_id:?}")]
    SourceMismatch {
        binding_id: String,
        coordinate: &'static str,
    },
    #[error("guard {index} rejected binding {binding_id:?}")]
    GuardRejected { binding_id: String, index: usize },
    #[error("invariant {index} rejected binding {binding_id:?}")]
    InvariantRejected { binding_id: String, index: usize },
    #[error("hook failed for binding {binding_id:?}: {source}")]
    Hook {
        binding_id: String,
        #[source]
        source: HookError,
    },
    #[error("command effect {effect_id:?} unavailable: no launch authority")]
    CommandUnavailable { effect_id: String },
}

fn invalid(field: impl Into<String>) -> BoardEvaluationError {
    BoardEvaluationError::InvalidInput {
        field: field.into(),
    }
}

fn identity(value: &str, field: &str) -> Result<(), BoardEvaluationError> {
    if value.trim().is_empty() || value.trim() != value {
        return Err(invalid(field));
    }
    Ok(())
}

fn board_for<'a>(
    definitions: &'a [WorkflowDefinition],
    binding: &BoardBindingInput,
) -> Result<(&'a WorkflowDefinition, &'a BoardDeclaration), BoardEvaluationError> {
    let mut candidates = definitions.iter().filter(|def| {
        def.id == binding.workflow_id && def.content_hash() == binding.definition_hash
    });
    let Some(def) = candidates.next() else {
        return Err(
            if definitions.iter().any(|def| def.id == binding.workflow_id) {
                BoardEvaluationError::DefinitionPinMismatch {
                    binding_id: binding.id.clone(),
                }
            } else {
                BoardEvaluationError::DefinitionUnavailable {
                    binding_id: binding.id.clone(),
                }
            },
        );
    };
    if candidates.next().is_some() {
        return Err(invalid("definitions/duplicate_pin"));
    }
    validate(def).map_err(|violations| BoardEvaluationError::InvalidDefinition {
        workflow_id: def.id.clone(),
        violations,
    })?;
    let board = def
        .board
        .as_ref()
        .ok_or_else(|| BoardEvaluationError::DefinitionUnavailable {
            binding_id: binding.id.clone(),
        })?;
    match (&board.axes.metadata, &binding.state) {
        (Some(axis), Some(state)) if axis.states.contains(state) => {}
        (None, None) => {}
        _ => return Err(invalid(format!("bindings/{}/state", binding.id))),
    }
    Ok((def, board))
}

fn predicate(
    runtime: &HookRuntime,
    def: &WorkflowDefinition,
    binding: &BoardBindingInput,
    predicate: &BoardPredicate,
    context: &Value,
) -> Result<bool, BoardEvaluationError> {
    let run = || -> Result<bool, HookError> {
        let kinds = HookKindRegistry::with_shipped(&def.hook_kinds)?;
        let kind = kinds.resolve(&predicate.kind)?;
        if !kind.allows_only(JsonShape::Boolean) {
            return Err(HookError::ResultSchema {
                kind: predicate.kind.clone(),
                expected: "boolean".into(),
                got: "non-boolean contract",
            });
        }
        let local = HookRuntime::with_kinds(runtime.limits(), runtime.seed(), kinds);
        let value = local.invoke(&predicate.kind, &predicate.expression, context)?;
        value.as_bool().ok_or_else(|| HookError::ResultSchema {
            kind: predicate.kind.clone(),
            expected: "boolean".into(),
            got: "non-boolean",
        })
    };
    run().map_err(|source| BoardEvaluationError::Hook {
        binding_id: binding.id.clone(),
        source,
    })
}

fn context(
    request: &BoardEvaluationInput,
    result: &BoardEvaluation,
    binding: &BoardBindingInput,
) -> Value {
    json!({"card": result.card, "bindings": result.bindings, "binding": binding,
        "transition_id": request.transition_id, "blockers": request.blockers,
        "evidence": request.evidence})
}

/// Evaluate all retained pins and invariants before returning any effect intent.
///
/// The supplied runtime contributes its limits and replay seed. Each binding uses
/// its own pinned definition's kind registry, not the selected binding's registry.
/// Required command capabilities always refuse; explicit blocked recording cannot
/// launch, probe, enqueue, or satisfy a successful-command dependency.
///
/// # Errors
/// Invalid/unresolved context, a rejected predicate, a sandbox failure, or a
/// required unavailable command rejects the entire proposal without host effects.
pub fn evaluate_board_transition(
    definitions: &[WorkflowDefinition],
    request: &BoardEvaluationInput,
    runtime: &HookRuntime,
) -> Result<BoardEvaluation, BoardEvaluationError> {
    identity(&request.card.id, "card/id")?;
    identity(&request.card.column, "card/column")?;
    if let Some(parent) = &request.card.parent {
        identity(parent, "card/parent")?;
    }
    identity(&request.binding_id, "binding_id")?;
    identity(&request.transition_id, "transition_id")?;
    let mut seen = HashSet::new();
    for binding in &request.bindings {
        identity(&binding.id, "bindings/id")?;
        identity(&binding.workflow_id, "bindings/workflow_id")?;
        if !seen.insert(&binding.id) {
            return Err(invalid("bindings/duplicate_id"));
        }
        board_for(definitions, binding)?;
    }
    let mut seen = HashSet::new();
    for blocker in &request.blockers {
        identity(&blocker.card_id, "blockers/card_id")?;
        identity(&blocker.binding_id, "blockers/binding_id")?;
        identity(&blocker.state, "blockers/state")?;
        if !seen.insert((&blocker.card_id, &blocker.binding_id)) {
            return Err(invalid("blockers/duplicate_binding"));
        }
    }
    let mut seen = HashSet::new();
    for evidence in &request.evidence {
        identity(&evidence.node_id, "evidence/node_id")?;
        identity(&evidence.snapshot, "evidence/snapshot")?;
        if !seen.insert((&evidence.node_id, &evidence.snapshot)) {
            return Err(invalid("evidence/duplicate_pin"));
        }
    }
    let selected = request
        .bindings
        .iter()
        .position(|b| b.id == request.binding_id)
        .ok_or_else(|| BoardEvaluationError::BindingUnavailable {
            binding_id: request.binding_id.clone(),
        })?;
    let binding = &request.bindings[selected];
    let (def, board) = board_for(definitions, binding)?;
    let transition = board
        .transitions
        .iter()
        .find(|t| t.id == request.transition_id)
        .ok_or_else(|| BoardEvaluationError::TransitionUnavailable {
            transition_id: request.transition_id.clone(),
        })?;
    if transition
        .from
        .state
        .as_ref()
        .is_some_and(|state| binding.state.as_ref() != Some(state))
    {
        return Err(BoardEvaluationError::SourceMismatch {
            binding_id: binding.id.clone(),
            coordinate: "state",
        });
    }
    if transition
        .from
        .column
        .as_ref()
        .is_some_and(|column| &request.card.column != column)
    {
        return Err(BoardEvaluationError::SourceMismatch {
            binding_id: binding.id.clone(),
            coordinate: "column",
        });
    }
    for effect in &transition.effects {
        if let BoardEffect::Command {
            id,
            when_unavailable: CommandUnavailable::Refuse,
            ..
        } = effect
        {
            return Err(BoardEvaluationError::CommandUnavailable {
                effect_id: id.clone(),
            });
        }
    }
    let mut result = BoardEvaluation {
        card: request.card.clone(),
        bindings: request.bindings.clone(),
        resolved: false,
        effects: Vec::new(),
    };
    let before = context(request, &result, binding);
    for (index, guard) in transition.guards.iter().enumerate() {
        if !predicate(runtime, def, binding, guard, &before)? {
            return Err(BoardEvaluationError::GuardRejected {
                binding_id: binding.id.clone(),
                index,
            });
        }
    }
    if let Some(state) = &transition.to.state {
        result.bindings[selected].state = Some(state.clone());
    }
    if let Some(column) = &transition.to.column {
        result.card.column = column.clone();
    }
    for retained in &result.bindings {
        let (def, board) = board_for(definitions, retained)?;
        let after = context(request, &result, retained);
        for (index, invariant) in board.invariants.iter().enumerate() {
            if !predicate(runtime, def, retained, invariant, &after)? {
                return Err(BoardEvaluationError::InvariantRejected {
                    binding_id: retained.id.clone(),
                    index,
                });
            }
        }
    }
    let after = context(request, &result, &result.bindings[selected]);
    result.resolved = predicate(
        runtime,
        def,
        &result.bindings[selected],
        &board.resolution,
        &after,
    )?;
    result.effects = transition
        .effects
        .iter()
        .map(|effect| match effect {
            BoardEffect::Command { id, payload, .. } => BoardEffectIntent::Command {
                id: id.clone(),
                payload: payload.clone(),
                status: BlockedStatus::Blocked,
                reason: "no launch authority",
            },
            BoardEffect::Publication { id, payload } => BoardEffectIntent::Publication {
                id: id.clone(),
                payload: payload.clone(),
                status: PendingStatus::Pending,
            },
        })
        .collect();
    Ok(result)
}
