//! Italian interface text for values that come from the core.

use shellgate_core::{Action, EditError, Failure, Kind, LiveError, Reason, ResolveError, SyncError};

pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Server => "Server SSH",
        Kind::Container => "Container",
        Kind::Service => "Stack e servizi",
        Kind::Kubernetes => "Kubernetes",
        Kind::Aws => "AWS",
        Kind::Local => "Questo PC",
        Kind::Shell => "Ambienti shell",
        Kind::Other => "Altro",
    }
}

/// What the detail of an item of this kind is.
pub fn detail(kind: Kind) -> &'static str {
    match kind {
        Kind::Container => "Immagine",
        Kind::Kubernetes => "Namespace",
        Kind::Service => "Immagine o nodo",
        _ => "Indirizzo",
    }
}

pub fn blocked(error: &ResolveError) -> String {
    match error {
        ResolveError::Unsupported(kind) => format!("Le connessioni di tipo {kind} non si possono ancora aprire."),
        ResolveError::UnsupportedOption(option) => format!("Usa un'opzione non ancora supportata: {option}."),
        ResolveError::MissingReference => "Dipende da una connessione mancante o non leggibile.".into(),
        ResolveError::Cycle => "Le connessioni da cui dipende formano un ciclo.".into(),
        ResolveError::NoAddress => "L'indirizzo non è ancora noto: aggiorna lo stato.".into(),
        ResolveError::Stopped => "Non è in esecuzione.".into(),
        ResolveError::NoNode(node) => format!("Gira sul nodo {node}, che nessuna connessione SSH raggiunge."),
        ResolveError::NoShell => "È un insieme di container: apri uno di quelli.".into(),
        ResolveError::OtherVault => "Dipende da una connessione di un altro vault.".into(),
        ResolveError::Unsafe(field) => format!("Contiene caratteri non ammessi: {field}."),
    }
}

pub fn live_error(error: &LiveError) -> String {
    match error {
        LiveError::Resolve(error) => blocked(error),
        LiveError::Timeout => "Nessuna risposta entro il tempo previsto.".into(),
        LiveError::Start { program, .. } => format!("Non riesco ad avviare {program}: è installato?"),
        _ => error.to_string(),
    }
}

pub fn action(action: Action) -> &'static str {
    match action {
        Action::Start => "Avvia",
        Action::Stop => "Arresta",
        Action::Restart => "Riavvia",
        Action::Update => "Aggiorna immagine",
        Action::Scale(_) => "Scala",
    }
}

/// Words of AWS, Kubernetes and Docker. The others are shown as they are.
pub fn state(state: &str) -> String {
    match state.to_lowercase().as_str() {
        "running" => "In esecuzione",
        "stopped" | "exited" => "Arrestato",
        "stopping" | "shutting-down" => "In arresto",
        "pending" | "starting" | "preparing" | "restarting" => "In avvio",
        "paused" => "In pausa",
        "succeeded" => "Completato",
        "failed" => "Non riuscito",
        "missing" | "terminated" => "Non esiste più",
        _ => return state.into(),
    }
    .into()
}

pub fn sync_error(error: &SyncError) -> String {
    match error {
        SyncError::Timeout { .. } => "Il repository non risponde: l'agente SSH potrebbe essere bloccato.".into(),
        SyncError::NotAVault => "Il repository non contiene un vault di XPipe.".into(),
        SyncError::UnsupportedVersion(version) => {
            format!("Il vault ha il formato {version}, che questa versione non sa scrivere.")
        }
        SyncError::Unmergeable(file) => format!("Cambiato da entrambe le parti e non unibile: {file}."),
        SyncError::Git { step, message } => format!("git {step}: {message}"),
        SyncError::Start(_) | SyncError::Lock(_) | SyncError::Paths(_) => error.to_string(),
    }
}

pub fn edit_error(error: &EditError) -> String {
    match error {
        EditError::ReadOnly => "Questa voce è in sola lettura.".into(),
        EditError::Encrypted => "La voce è cifrata e non si può ancora modificare.".into(),
        EditError::Invalid(field) => {
            let field = match *field {
                "name" => "Nome",
                "tag" => "Tag",
                "host name" => "Host",
                "port" => "Porta",
                _ => "Utente",
            };
            format!("{field}: campo vuoto o con caratteri non ammessi.")
        }
        EditError::Loop => "Il passaggio scelto riporterebbe a questa connessione.".into(),
        EditError::InUse(names) => format!("È usata da altre voci: {}.", names.join(", ")),
        EditError::File { .. } | EditError::Malformed(_) | EditError::Paths(_) => error.to_string(),
    }
}

pub fn failure(failure: &Failure) -> &'static str {
    match failure.reason {
        Reason::UnknownName => "Il nome dell'host non esiste.",
        Reason::Unreachable => "Il sistema non risponde.",
        Reason::NoHandshake => "Accetta connessioni ma non risponde come server SSH.",
        Reason::HostKey => "La chiave del server è nuova o è cambiata: apri un terminale per verificarla.",
        Reason::AgentSilent => "L'agente SSH non risponde: forse è bloccato o attende un'approvazione.",
        Reason::AgentMissing => "L'agente SSH non è in esecuzione.",
        Reason::AgentRefused => "L'agente SSH ha rifiutato di usare la chiave.",
        Reason::Denied => "Il server ha rifiutato l'accesso.",
        Reason::Stopped => "Non è in esecuzione.",
        Reason::Timeout => "Nessuna risposta entro il tempo previsto.",
        Reason::Other => "Il passaggio non è riuscito.",
    }
}

/// A field of the vault files.
pub fn field_name(field: &str) -> &str {
    match field {
        "name" => "nome",
        "tags" => "tag",
        "notes" => "note",
        "host" => "host",
        "port" => "porta",
        "gateway" => "passaggio",
        "categoryUuid" => "categoria",
        _ if field.starts_with("identity") => "accesso",
        _ => field,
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
