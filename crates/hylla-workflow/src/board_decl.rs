//! Board semantics belong to the definition pin, not to column names or containment.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::hooks::{HookKindRegistry, JsonShape};
use crate::{ValidationCode, ValidationError, WorkflowDefinition};

/// Independent axes avoid making placement imply metadata state or completion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardDeclaration {
    pub axes: BoardAxes,
    pub transitions: Vec<BoardTransition>,
    pub invariants: Vec<BoardPredicate>,
    pub resolution: BoardPredicate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardAxes {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<BoardMetadataAxis>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<BoardPlacementAxis>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardMetadataAxis {
    pub states: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardPlacementAxis {
    pub columns: Vec<String>,
}

/// An omitted coordinate leaves that axis unconstrained and unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardEndpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardTransition {
    pub id: String,
    pub from: BoardEndpoint,
    pub to: BoardEndpoint,
    pub guards: Vec<BoardPredicate>,
    pub effects: Vec<BoardEffect>,
}

/// The existing hook registry supplies the boolean contract and sandbox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardPredicate {
    pub kind: String,
    pub expression: String,
}

/// Classification is a capability, never an interpretation of the effect id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, tag = "capability", rename_all = "snake_case")]
pub enum BoardEffect {
    Command {
        id: String,
        #[serde(default)]
        when_unavailable: CommandUnavailable,
        payload: serde_json::Value,
    },
    Publication {
        id: String,
        payload: serde_json::Value,
    },
}

impl BoardEffect {
    pub fn id(&self) -> &str {
        match self {
            Self::Command { id, .. } | Self::Publication { id, .. } => id,
        }
    }
}

/// Recording pending intent requires an explicit choice; it grants no launch authority.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CommandUnavailable {
    #[default]
    Refuse,
    RecordBlocked,
}

fn violation(
    errs: &mut Vec<ValidationError>,
    code: ValidationCode,
    path: &str,
    message: impl Into<String>,
) {
    errs.push(ValidationError {
        code,
        path: path.to_owned(),
        message: message.into(),
    });
}

fn identities<'a>(
    values: impl IntoIterator<Item = &'a str>,
    path: &str,
    errs: &mut Vec<ValidationError>,
) {
    let mut seen = HashSet::new();
    for (i, value) in values.into_iter().enumerate() {
        if value.trim().is_empty() || value.trim() != value || !seen.insert(value) {
            violation(
                errs,
                ValidationCode::BoardIdentityInvalid,
                &format!("{path}/{i}"),
                "identity must be nonblank, unpadded and unique in its collection",
            );
        }
    }
}

fn predicate(
    value: &BoardPredicate,
    path: &str,
    kinds: Option<&HookKindRegistry>,
    errs: &mut Vec<ValidationError>,
) {
    if value.expression.trim().is_empty() {
        violation(
            errs,
            ValidationCode::BoardPredicateInvalid,
            &format!("{path}/expression"),
            "boolean expression must not be blank",
        );
    }
    if let Some(kinds) = kinds {
        match kinds.resolve(&value.kind) {
            Ok(kind) if kind.allows_only(JsonShape::Boolean) => {}
            Ok(_) => violation(
                errs,
                ValidationCode::BoardPredicateInvalid,
                &format!("{path}/kind"),
                "board predicate kind must admit only boolean results",
            ),
            Err(error) => violation(
                errs,
                ValidationCode::BoardPredicateInvalid,
                &format!("{path}/kind"),
                error.to_string(),
            ),
        }
    }
}

fn endpoint(value: &BoardEndpoint, axes: &BoardAxes, path: &str, errs: &mut Vec<ValidationError>) {
    if value.state.is_none() && value.column.is_none() {
        violation(
            errs,
            ValidationCode::BoardEndpointInvalid,
            path,
            "transition endpoint must name at least one coordinate",
        );
    }
    if let Some(state) = &value.state {
        if !axes
            .metadata
            .as_ref()
            .is_some_and(|axis| axis.states.contains(state))
        {
            violation(
                errs,
                ValidationCode::BoardEndpointInvalid,
                &format!("{path}/state"),
                format!("state {state:?} is not declared on the metadata axis"),
            );
        }
    }
    if let Some(column) = &value.column {
        if !axes
            .placement
            .as_ref()
            .is_some_and(|axis| axis.columns.contains(column))
        {
            violation(
                errs,
                ValidationCode::BoardEndpointInvalid,
                &format!("{path}/column"),
                format!("column {column:?} is not declared on the placement axis"),
            );
        }
    }
}

pub(crate) fn validate_board(def: &WorkflowDefinition, errs: &mut Vec<ValidationError>) {
    let Some(board) = &def.board else { return };
    let kinds = match HookKindRegistry::with_shipped(&def.hook_kinds) {
        Ok(kinds) => Some(kinds),
        Err(error) => {
            violation(
                errs,
                ValidationCode::BoardPredicateInvalid,
                "hook_kinds",
                error.to_string(),
            );
            None
        }
    };
    if board.axes.metadata.is_none() && board.axes.placement.is_none() {
        violation(
            errs,
            ValidationCode::BoardAxisInvalid,
            "board/axes",
            "at least one board axis must be declared",
        );
    }
    for (path, values) in [
        (
            "board/axes/metadata/states",
            board.axes.metadata.as_ref().map(|axis| &axis.states),
        ),
        (
            "board/axes/placement/columns",
            board.axes.placement.as_ref().map(|axis| &axis.columns),
        ),
    ] {
        if let Some(values) = values {
            if values.is_empty() {
                violation(
                    errs,
                    ValidationCode::BoardAxisInvalid,
                    path,
                    "declared axis must have at least one identity",
                );
            }
            identities(values.iter().map(String::as_str), path, errs);
        }
    }
    identities(
        board.transitions.iter().map(|t| t.id.as_str()),
        "board/transitions",
        errs,
    );
    // Effect identities belong to the declaration pin, not to handler names.
    identities(
        board
            .transitions
            .iter()
            .flat_map(|t| t.effects.iter().map(BoardEffect::id)),
        "board/effects",
        errs,
    );
    for (i, transition) in board.transitions.iter().enumerate() {
        let path = format!("board/transitions/{i}");
        endpoint(&transition.from, &board.axes, &format!("{path}/from"), errs);
        endpoint(&transition.to, &board.axes, &format!("{path}/to"), errs);
        for (j, guard) in transition.guards.iter().enumerate() {
            predicate(guard, &format!("{path}/guards/{j}"), kinds.as_ref(), errs);
        }
    }
    for (i, invariant) in board.invariants.iter().enumerate() {
        predicate(
            invariant,
            &format!("board/invariants/{i}"),
            kinds.as_ref(),
            errs,
        );
    }
    predicate(&board.resolution, "board/resolution", kinds.as_ref(), errs);
}
