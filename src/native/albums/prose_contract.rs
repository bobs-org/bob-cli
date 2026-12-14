//! The fields and choices every prose album carries, with the words bob
//! writes for them. `bob albums check` names what an album lacks, and
//! `prose.set` adds exactly that, so the two can't disagree.

use super::prose_binding::{
    HOST_FIELD, ORDER_FIELD, PLACEMENT_FIELD, ROLE_FIELD, STATUS_FIELD,
};
use crate::native::records::schema::{FieldKind, RecordType};

pub(crate) struct ContractChoice {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) description: &'static str,
}

pub(crate) struct ContractField {
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(crate) description: &'static str,
    pub(crate) required: bool,
    pub(crate) kind: ContractKind,
}

pub(crate) enum ContractKind {
    /// Choices the album must declare; it may declare others too.
    Choices(&'static [ContractChoice]),
    Link,
    Text,
    Number,
}

impl ContractKind {
    /// The schema's own name for this kind, as `values:` spells it.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Choices(_) => "choices",
            Self::Link => "link",
            Self::Text => "text",
            Self::Number => "number",
        }
    }

    pub(crate) fn choices(&self) -> &'static [ContractChoice] {
        match self {
            Self::Choices(choices) => choices,
            _ => &[],
        }
    }
}

impl ContractField {
    /// What the field must be, as a noun phrase.
    pub(crate) fn wanted(&self) -> String {
        match &self.kind {
            ContractKind::Choices(choices) => {
                let keys =
                    choices.iter().map(|choice| choice.key).collect::<Vec<_>>();
                format!("choices ({})", keys.join(", "))
            }
            ContractKind::Link => "a link".to_owned(),
            ContractKind::Text => "text".to_owned(),
            ContractKind::Number => "a number".to_owned(),
        }
    }
}

const STATUS: &[ContractChoice] = &[
    ContractChoice {
        key: "seed",
        label: "🌱 Seed",
        description: "Not yet triaged for this piece.",
    },
    ContractChoice {
        key: "to_write",
        label: "✍️ To write",
        description: "Triaged and wanted; its prose isn't in the piece yet.",
    },
    ContractChoice {
        key: "placed",
        label: "📌 Placed",
        description:
            "Covered by prose in the piece, not just linked; edit the piece from now on.",
    },
    ContractChoice {
        key: "later",
        label: "⏭️ Later",
        description: "Kept for a future piece, not this one.",
    },
    ContractChoice {
        key: "cut",
        label: "✂️ Cut",
        description: "Dropped from this piece, but kept on record.",
    },
];

const ROLE: &[ContractChoice] = &[
    ContractChoice {
        key: "anchor",
        label: "⚓ Anchor",
        description:
            "Earns its own 100–300 word beat because the piece or its folds lean on it.",
    },
    ContractChoice {
        key: "fold",
        label: "📎 Fold",
        description: "Earns 1–3 sentences inside its host anchor's beat.",
    },
];

/// In the order bob adds them. `status` leads the record; the others follow
/// the section field.
pub(crate) const CONTRACT: &[ContractField] = &[
    ContractField {
        key: STATUS_FIELD,
        label: "Status",
        description:
            "Where this stands: triage each seed once, then mark it Placed when the piece covers it.",
        required: true,
        kind: ContractKind::Choices(STATUS),
    },
    ContractField {
        key: ROLE_FIELD,
        label: "Role",
        description:
            "Whether this earns its own beat or lives inside another; choose Fold when torn.",
        required: false,
        kind: ContractKind::Choices(ROLE),
    },
    ContractField {
        key: HOST_FIELD,
        label: "Host",
        description:
            "The anchor, in the same section, whose beat this fold lives in.",
        required: false,
        kind: ContractKind::Link,
    },
    ContractField {
        key: PLACEMENT_FIELD,
        label: "Placement",
        description: "One line saying the job this beat does where it lands.",
        required: false,
        kind: ContractKind::Text,
    },
    ContractField {
        key: ORDER_FIELD,
        label: "Order",
        description:
            "Story position among its siblings; bob manages it, so move beats instead of typing it.",
        required: false,
        kind: ContractKind::Number,
    },
];

pub(crate) fn contract_field(key: &str) -> Option<&'static ContractField> {
    CONTRACT.iter().find(|field| field.key == key)
}

/// Contract fields and choices the schema does not declare as needed.
pub(crate) fn contract_gaps(record_type: &RecordType) -> Vec<String> {
    let mut gaps = Vec::new();
    for wanted in CONTRACT {
        let declared = record_type.field(wanted.key).filter(|field| {
            !field.list && field.kind.kind_name() == wanted.kind.name()
        });
        let Some(declared) = declared else {
            gaps.push(format!("`{}` as {}", wanted.key, wanted.wanted()));
            continue;
        };
        if let FieldKind::Choices(choices) = &declared.kind {
            gaps.extend(
                wanted
                    .kind
                    .choices()
                    .iter()
                    .filter(|want| {
                        !choices.iter().any(|choice| choice.value == want.key)
                    })
                    .map(|want| {
                        format!("the `{}` choice `{}`", wanted.key, want.key)
                    }),
            );
        }
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::{CONTRACT, ROLE, STATUS};
    use crate::native::albums::prose_binding::{ROLE_CHOICES, STATUS_CHOICES};

    #[test]
    fn the_contract_matches_the_words_the_beat_plan_reads() {
        let keys = |choices: &'static [super::ContractChoice]| {
            choices.iter().map(|choice| choice.key).collect::<Vec<_>>()
        };
        assert_eq!(keys(STATUS), STATUS_CHOICES);
        assert_eq!(keys(ROLE), ROLE_CHOICES);
    }

    #[test]
    fn scaffolded_descriptions_pass_the_schema_checks_for_new_text() {
        for field in CONTRACT {
            let choices = field.kind.choices().iter();
            for text in choices
                .map(|choice| choice.description)
                .chain([field.description])
            {
                assert!(text.chars().count() <= 140, "{text}");
                assert_eq!(
                    crate::native::records::schema::normalize_description_text(
                        text
                    ),
                    text
                );
            }
        }
    }
}
