//! Italian interface text for values that come from the core.

use shellgate_core::{Kind, ResolveError};

pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Server => "Server SSH",
        Kind::Container => "Container",
        Kind::Kubernetes => "Kubernetes",
        Kind::Aws => "AWS",
        Kind::Local => "Questo PC",
        Kind::Shell => "Ambienti shell",
        Kind::Other => "Altro",
    }
}

pub fn blocked(error: &ResolveError) -> String {
    match error {
        ResolveError::Unsupported(kind) => format!("Le connessioni di tipo {kind} non si possono ancora aprire."),
        ResolveError::UnsupportedOption(option) => format!("Usa un'opzione non ancora supportata: {option}."),
        ResolveError::MissingReference => "Dipende da una connessione mancante o non leggibile.".into(),
        ResolveError::Cycle => "Le connessioni da cui dipende formano un ciclo.".into(),
        ResolveError::Unsafe(field) => format!("Contiene caratteri non ammessi: {field}."),
    }
}

pub fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "adesso".into(),
        60..3600 => format!("{} min fa", seconds / 60),
        3600..86_400 => format!("{} h fa", seconds / 3600),
        86_400..172_800 => "ieri".into(),
        _ => format!("{} giorni fa", seconds / 86_400),
    }
}
