# Shellgate

Hub desktop per aprire shell e file su sistemi remoti annidati, compatibile con i vault XPipe v24+. Il piano, con le fasi e le decisioni, è in `docs/PLAN.md`.

- `crates/core`: vault, percorsi, configurazione SSH, avvio dei processi. Nessun codice GPUI.
- `crates/cli`: eseguibile `shellgate`: CLI, `tui/` (ratatui) e `mcp.rs` (rmcp).
- `crates/app`: eseguibile `shellgate-app`, GPUI con `gpui-winui`. Testi in inglese dentro `tr!`, con la traduzione in `locales/it.yml` (un test controlla che ci siano tutte); CLI e messaggi del core solo in inglese.

## Regole

- Mai scrivere in `~/.xpipe`: si modifica solo il clone git del workspace, sotto `%LOCALAPPDATA%\shellgate\vaults`.
- Il JSON del vault si scrive solo con `json::to_string`, partendo dal file letto: XPipe e Shellgate devono produrre gli stessi byte.
- Nuove versioni del formato: provarle con XPipe, poi alzare `NEWEST_WRITABLE` in `vault.rs`.
- Processi che possono bloccarsi (rete, agenti) passano da `process::run`, con un tempo massimo.
- Ogni valore del vault è input non fidato: passa da `ssh_config::is_safe`, o da un controllo più stretto, prima di arrivare a un comando o a un file di configurazione.
- Un riferimento tra voci passa da `Catalog::refer`, che impedisce di usare quelle di un altro vault.
- AWS, Kubernetes e Docker si interrogano solo su richiesta dell'utente o dopo che l'ha già fatto: possono chiedere un'approvazione.
- Ciò che non è supportato va rifiutato con un `ResolveError`, mai ignorato.
- Il quoting remoto passa solo da `quote.rs` e deve valere per shell POSIX e `fish`.
- I file si scrivono solo con `copy_file` e `copy_dir`: file temporaneo, controllo della versione, poi rinomina. Mai direttamente sull'originale.
- I nomi che arrivano da altri sistemi diventano una destinazione solo con `Files::place`, mai con `join`.
- Un indirizzo di repository passa da `Repository::parse`: solo HTTP e SSH, mai password. Altre forme possono eseguire programmi.
- Uno script del vault parte solo dopo che l'utente ne ha visto il testo, ripulito da `visible`; l'approvazione vale per quel testo (`Script::digest`), non per la voce.
- Un tunnel ascolta solo su `127.0.0.1` e non deve sopravvivere al programma.
- Un'icona si scarica solo su scelta dell'utente; nel vault va l'immagine, mai un indirizzo da contattare. Quelle del vault passano da `icon::load`, che ne limita le dimensioni.
- Le chiamate OLE di `exchange.rs` non si fanno dentro un `update` di GPUI: Windows può richiamare la finestra.
- MCP: un agente vede solo le connessioni di `Workspace::agent_connections`; delle altre non deve sapere nemmeno che esistono. Liste e log sono liberi, tutto il resto passa da `Call::ask` (finestra `shellgate-app --approve`, valida per il digest della richiesta); in produzione niente modifiche. Ogni azione va nel registro prima di partire.
- TUI: tasti, pulsanti, barra in basso, aiuto e menu nascono dallo stesso `Command`; i lavori lenti passano da `App::work`; il testo di altri sistemi passa da `visible`.
- Windows Terminal avvia `shellgate --workspace <nome> exec <id>`, mai il comando vero.
- `gpui-pre` resta alla versione esatta richiesta da `gpui-winui`.

## Comandi

    cargo test
    cargo test -- --ignored        # portachiavi di questo PC e vault reale in SHELLGATE_VAULT, in sola lettura
    cargo clippy --all-targets
    cargo run -p shellgate -- ls
    cargo build && target/debug/shellgate-app.exe
    installer/build.ps1            # installer in target/installer, con Inno Setup

`shellgate-app` cerca `shellgate.exe` nella propria cartella: compilare l'intero workspace. `SHELLGATE_VAULT` indica un vault diverso.
