# Shellgate

Hub desktop per aprire shell e file su sistemi remoti annidati, compatibile con i vault XPipe v24+. Il piano, con le fasi e le decisioni, è in `docs/PLAN.md`.

- `crates/core`: vault, percorsi, configurazione SSH, avvio dei processi. Nessun codice GPUI.
- `crates/cli`: eseguibile `shellgate`.
- `crates/app`: eseguibile `shellgate-app`, GPUI con `gpui-winui`. Testi in italiano; CLI e messaggi del core in inglese.

## Regole

- Il vault XPipe si legge soltanto. Mai scrivere in `~/.xpipe`.
- Ogni valore del vault è input non fidato: passa da `ssh_config::is_safe` prima di arrivare a un comando o a un file di configurazione.
- Ciò che non è supportato va rifiutato con un `ResolveError`, mai ignorato.
- Il quoting remoto passa solo da `quote.rs` e deve valere per shell POSIX e `fish`.
- Windows Terminal avvia `shellgate exec <id>`, mai il comando vero.
- `gpui-pre` resta alla versione esatta richiesta da `gpui-winui`.

## Comandi

    cargo test
    cargo clippy --all-targets
    cargo run -p shellgate -- ls
    cargo build && target/debug/shellgate-app.exe

`shellgate-app` cerca `shellgate.exe` nella propria cartella: compilare l'intero workspace. `SHELLGATE_VAULT` indica un vault diverso.
