# Shellgate: piano

Hub desktop per aprire shell e file su sistemi remoti annidati. App originale in Rust + GPUI: stesse esigenze coperte da XPipe, ma nome, interfaccia e codice propri.

Design: https://claude.ai/artifact/CHQtkDohe5yqptW2eQrwfc

## Dati di partenza (28/12/2026)

- Vault XPipe locale: 522 voci. Le più frequenti: 156 istanze EC2, 127 ambienti shell, 41 container Docker, 39 server SSH, 32 pod Kubernetes, 28 bucket S3. Una sola voce ciascuna per RDP, VNC e WSL; 3 comandi LXD.
- XPipe è open core: il core è Apache 2.0, ma la libreria di gestione delle shell e le funzioni a pagamento sono chiuse. Quella parte va progettata da zero. Sono chiusi anche la sincronizzazione git e la gestione di utenti e ruoli del vault.
- Il vault sincronizzato contiene 290 voci su 522. Su questo PC la distro WSL di lavoro è NixOS; `gh`, `glab`, `idea`, `pycharm`, `PhpStorm` e `code` sono già disponibili.
- `gpui-kit` 1.2.0 fissa `gpui =0.3.0`. `gpui-terminal` 0.1.0 richiede `gpui ^0.2.2`, quindi non è utilizzabile insieme.

## Decisioni

| Tema | Scelta | Motivo | Costo |
|---|---|---|---|
| SSH | Eseguire l'`ssh` di sistema | Eredita `~/.ssh/config`, ProxyJump, agenti e chiavi FIDO | Errori da ricavare dal testo di stderr |
| File su SSH | Gli stessi comandi POSIX dei container, in una sessione `sh` attraverso `ssh`, `docker exec`, `wsl` | Un solo modo per host, container, pod e `sudo`, dove SFTP manca. `russh-sftp` richiederebbe `tokio` e un secondo percorso | Restano esclusi gli account solo SFTP e i server SSH Windows |
| File nei container | Comandi POSIX e `tar` via `exec` | SFTP nei container di solito non c'è | Le immagini distroless restano escluse |
| Docker, Kubernetes, AWS | CLI già installate, con output JSON | Riusano contesti, SSO e profili esistenti | Dipendenza dalle CLI |
| Terminale | Esterno, Windows Terminal | Scrivere un emulatore è un progetto a sé | Nessun terminale dentro la finestra |
| Dati | Il formato del vault XPipe (v24+) è il formato nativo | Sincronizzazione nei due sensi senza convertitore | Dipendiamo da un formato altrui: vedi "Vault" |
| Segreti | Quelli nuovi: riferimenti a 1Password (`op://`) o portachiavi di sistema (`keyring`). Quelli già cifrati nel vault si leggono e si conservano | Nessuno schema crittografico nuovo | I segreti nel portachiavi non si sincronizzano |
| CLI, TUI, MCP | Un solo eseguibile `shellgate`, senza demone: legge gli stessi file dell'app | Funziona anche ad app chiusa | Serve un blocco sui file in scrittura |
| UI | `gpui-winui` 0.1.0 (Apache 2.0) al posto di `gpui-kit` | Controlli WinUI 3 per GPUI, tema e Mica già pronti | Una sola versione pubblicata, creato il 3/12/2026; obbliga a `gpui-pre =0.3.16` invece di `gpui` 0.3.0 |
| Crate o codice proprio | Un crate dove il problema è generale e già risolto: `rust-i18n`, `jiff`, `tempfile`, `tar`, `humansize`, `windows`. Le CLI già installate per SSH, Docker, Kubernetes e AWS | `russh`, `bollard`, `kube`, `aws-sdk-s3` dovrebbero rifare agenti, contesti e SSO che le CLI hanno già | Codice proprio per il quoting (`shlex` non copre `fish`) e per offrire file remoti a Windows (`virtual-file-transfer` 0.1.0 vuole l'elenco completo prima del rilascio e legge nel thread della finestra) |
| Lingua | Interfaccia in inglese, con traduzione italiana in `locales/it.yml` | Il testo inglese è anche la chiave | CLI e messaggi del core solo in inglese |

## Modello

Una connessione è un **percorso**: una sequenza di passaggi, ciascuno con il proprio modo di entrare.

    enum Hop { Local, Ssh, Ssm, Docker, Kube, Wsl }

- Ogni passaggio trasforma un comando (programma + argomenti) nel comando che lo esegue un livello più dentro. Il quoting dipende dalla shell di quel livello ed è il punto più delicato: funzione pura, test dedicati.
- Terminale, file e azioni usano lo stesso percorso.
- EC2 non è un passaggio: è una fonte che scopre istanze e produce passaggi SSH, oppure SSM dove il vault lo richiede (`useSsm`).
- Docker, Compose e Swarm si usano dalla CLI `docker` del server, raggiunto via SSH. Un task Swarm gira su un certo nodo: il percorso passa dall'SSH di quel nodo, poi `docker exec`.

Tre crate: `shellgate-core` (percorsi, processi, vault, senza GPUI), `shellgate` (CLI, TUI, MCP) e `shellgate-app` (interfaccia). CLI e app sono eseguibili separati perché su Windows un programma è o da console o grafico. Nessun sistema di plugin.

## Vault

### Compatibilità con XPipe
Verificato nel sorgente di XPipe 25.5 e nella struttura del vault locale (versione 25.4):

- `stores/<uuid>/` contiene `store.json` e `entry.json`, sincronizzati, più eventuali `notes.md` e `notes.json`. `state.json` resta locale.
- I segreti usano AES-256-GCM (IV 12 byte, tag 128 bit). La chiave deriva con Argon2id (12 MiB, 3 iterazioni) dal file `vaultkey`.
- XPipe scarta i campi che non conosce. Una cartella in `stores/` senza i suoi file viene eliminata.

Regole:

1. Shellgate lavora su un proprio clone del repository, mai dentro `~/.xpipe`. Lo scambio con XPipe passa da git. Le voci che XPipe non sincronizza si leggono da `~/.xpipe` e restano in sola lettura.
2. I campi e i tipi sconosciuti si conservano byte per byte; si riscrive solo la voce modificata.
3. Ciò che XPipe non ha (EFS, repository collegati) sta in `shellgate/`, per UUID, mai in `stores/`.
4. Con una `vaultversion` principale non ancora provata il vault si apre in sola lettura. I vault precedenti alla 24 vanno prima migrati con XPipe.
5. Conflitti: si uniscono per campo; se cambia lo stesso campo sceglie l'utente.
6. I vault XPipe con passphrase utente o ruoli restano esclusi: quel codice è chiuso. Le voci cifrate così si mostrano come non accessibili e non si toccano.

### Workspace
Un workspace è una cartella con le proprie impostazioni e uno o più vault, per esempio personale e team insieme. Ogni vault ha il suo repository git. Si cambia dall'app o con `shellgate -w <nome>`.

### Vault del team
XPipe usa un repository condiviso con una chiave per ruolo, presa dal password manager. Chi ha un ruolo può modificare tutto ciò che quel ruolo vede; togliere un ruolo non cancella la storia git. Attenzione: senza utenti o ruoli, `vaultkey` è nel repository, quindi chi legge il repository può decifrare i segreti.

Scelte di Shellgate:

- **Repository separato** dal vault personale, mai categorie condivise dello stesso repository.
- **Nessun segreto nel vault del team.** Una connessione indica quale identità serve; ogni membro la associa alla propria in locale. Per credenziali comuni si usa un riferimento `op://` a un vault 1Password condiviso: accessi e revoche restano lì.
- **Pubblicazione esplicita.** Si copia una connessione alla volta, con anteprima. Passano solo i campi di un elenco ammesso; password, chiavi, utente personale, percorsi locali, note e stato restano fuori. Un controllo prima del push blocca ciò che somiglia a un segreto.
- **Le modifiche altrui non sono fidate.** Script, `ProxyCommand` e opzioni SSH aggiuntive in arrivo dal team possono eseguire codice sul PC: richiedono approvazione locale a ogni cambiamento.
- **Limiti:** nomi e host sono leggibili da chi ha accesso al repository, e l'autore dei commit è visibile. I permessi sono quelli di GitHub o GitLab.

## Funzioni richieste

| Funzione | Come | Limite |
|---|---|---|
| Browser file | Comandi POSIX e `tar` su SSH, WSL, container e pod; trascinamento e copia/incolla tra i riquadri e con gli altri programmi | Servono `sh` e gli strumenti di base: distroless esclusi. SSM escluso |
| EC2 | CLI `aws`, SSH o SSM | `session-manager-plugin` da installare per SSM |
| S3 | CLI `aws`: sfoglia, scarica, carica, elimina con conferma | Rinominare è copia più eliminazione |
| EFS | I file system di rete già montati su un'istanza o in un pod si propongono nella casella del percorso | AWS non supporta EFS su Windows; nessun montaggio automatico, nessun elenco da `aws efs` |
| Docker Compose e Swarm | CLI `docker` del server via SSH: container raggruppati per stack, servizi, nodi e task Swarm, log, riavvio, scala, aggiornamento | La shell in un task richiede l'accesso SSH al suo nodo; servizi e nodi si vedono solo da un manager |
| CLI | `shellgate ls`, `open`, `exec`, `cp`, `tunnel`, `code`, con `--json` | |
| TUI | `shellgate tui`, con `ratatui`, mouse e tastiera: le stesse funzioni dell'app, file compresi | Le icone si scelgono ma non si vedono; niente trascinamento |
| MCP | `shellgate mcp` via stdio, con `rmcp`. Disattivo finché non si abilita una connessione; sola lettura di base; lettura del contenuto dei file, comandi e scritture chiedono conferma in una finestra di Shellgate; registro delle azioni; mai segreti nelle risposte | L'output dei server remoti può contenere istruzioni ostili: per questo la conferma non è affidata all'agente AI |
| Agente SSH | Scelta per identità con `IdentityAgent`: OpenSSH di Windows, 1Password, Pageant, pipe o socket personalizzato; ponte verso WSL | Shellgate non custodisce chiavi |
| Repository | Vedi sotto | |

### Repository e IDE
- Il collegamento (URL, ramo, sottocartella) si salva sulla connessione o sul servizio e si sincronizza. La posizione del clone è per dispositivo e resta locale.
- GitHub, GitLab e istanze self-hosted: basta l'URL, l'autenticazione è quella di `git` già configurata. `gh` e `glab` servono solo per cercare repository.
- Prima di clonare si cercano cloni esistenti nelle cartelle di lavoro, confrontando l'URL remoto normalizzato.
- Destinazione `windows` o `wsl:<distro>`: valore globale, sostituibile per servizio. In WSL il clone lo fa il `git` della distro, nel suo file system.
- Clona Shellgate, poi l'IDE apre la cartella. Così il flusso è uguale per tutti e non dipende da URL `jetbrains://` non documentati.

| IDE | Windows | WSL |
|---|---|---|
| JetBrains | `idea`, `pycharm`, `phpstorm` con il percorso | Stesso comando con `\\wsl.localhost\<distro>\...` |
| VS Code | `code <percorso>` | `code --remote wsl+<distro> <percorso>` |
| OpenIDEA | `openidea <percorso>` | Percorso `\\wsl.localhost` da provare: la CLI documenta solo cartelle locali e `ssh://` |

### Icona del progetto
L'utente sceglie quale mostrare: un selettore elenca tutte le icone trovate (progetto, gruppo o proprietario, repository, favicon) più un file locale e l'icona del tipo. Finché non sceglie vale la prima disponibile, in quest'ordine:
1. GitLab: avatar del progetto, poi del gruppo. GitHub non ha un avatar per repository: si cerca un'icona nel repository, poi l'avatar del proprietario;
2. favicon del dominio o servizio collegato (`<link rel="icon">`, poi `/favicon.ico`);
3. icona del tipo di connessione.

- Le favicon si chiedono direttamente all'host, mai a servizi terzi: rivelerebbero i nomi interni.
- Il token GitHub o GitLab va solo al proprio host, mai ai reindirizzamenti verso altri domini.
- Limiti di dimensione e tempo, solo immagini, cache locale non sincronizzata. Un errore non blocca né segnala la connessione come guasta.

## Interfaccia

Linguaggio Fluent di Windows 11, con layout, icone e percorso a varchi propri.

| Superficie | Materiale | In GPUI 0.3 |
|---|---|---|
| Finestra | Mica (predefinito) o Mica Alt | `WindowBackgroundAppearance::MicaBackdrop` / `MicaAltBackdrop`, nativi via DWM da build 22621 |
| Ricerca | Acrylic | `gpui-winui` lo sostituisce con una tinta opaca. Per averlo serve un nostro popup con sfondo `Blurred` |
| Menu e altri riquadri a comparsa | Tinta di ripiego dell'Acrylic | Quella di `gpui-winui` |
| Contenuto e schede | Velature semitrasparenti sopra Mica | Colori normali |
| Ripiego | Tinta unita | Windows meno recenti o scelta dell'utente |

- Controlli: `TitleBar` con `AutoSuggestBox`, `NavigationView` (voci annidate, modalità compatta, Impostazioni in fondo), `Expander` per i gruppi, `InfoBar` per gli errori, `RadioButtons` e `ToggleSwitch` nelle impostazioni. Il percorso a varchi è l'unico componente tutto nostro.
- Riserva: `fluent-gpui-components` (0BSD), più attivo ma non pubblicato su crates.io.

- Movimento: ingressi 250-333 ms `cubic-bezier(0,0,0,1)`, spostamenti 250 ms `cubic-bezier(.55,.55,0,1)`, uscite 167 ms, dissolvenze 83 ms.
- `App::reduce_motion` deve seguire l'impostazione di Windows; tema e colore di accento anche.
- Segoe UI Variable si usa dal sistema, non si ridistribuisce. Le icone usano Segoe Fluent Icons dal sistema, più il simbolo del varco.

## Fasi

Ogni fase si chiude solo quando la verifica passa.

### 0. Prove di rischio
Codice usa e getta per sette domande:
1. SFTP su `ssh -s` funziona con l'OpenSSH di Windows, anche con ProxyJump?
2. Un comando con spazi, virgolette e `$` attraversa PowerShell, ssh e `docker exec` senza alterarsi?
3. Una lista GPUI di 1.000 voci ad albero è fluida e usabile da tastiera?
4. Un popup Acrylic sopra una finestra Mica si apre senza sfarfallio, prende il focus e si chiude cliccando fuori?
5. `gpui-winui` compila qui e regge `NavigationView` e 500 connessioni raggruppate in `Expander`?
6. Una voce modificata da Shellgate in un vault di prova torna leggibile in XPipe, e XPipe lascia intatta la cartella `shellgate/`?
7. Shell e copia di un file funzionano in un container dietro Portainer? (Portainer è stato poi escluso.)

Verifica: sette risposte sì. Con un no alla 6 la cartella `shellgate/` passa in un repository a parte, o la scrittura verso XPipe si ferma. Con un no alla 5 si prova `fluent-gpui-components`. Con un no alla 4 i riquadri diventano opachi. Con un no alla 1 si passa a `russh`; con un no alla 3 si ridiscute GPUI.

Esito del 28/12/2026: si procede con le scelte previste.

| # | Esito | Misure e vincoli |
|---|---|---|
| 1 | Sì | OpenSSH di Windows 9.5 e di MSYS2 10.6, diretto e con ProxyJump: 32 MiB identici in andata e ritorno. Apertura 0,2-0,5 s |
| 2 | Sì, senza Windows PowerShell | 13 argomenti ostili intatti attraverso ssh, bastion, seconda shell e un finto `docker exec`; anche con `docker exec` locale e con PowerShell 7. Windows PowerShell 5.1 li altera: Windows Terminal deve avviare `shellgate exec <uuid>`, mai un comando composto |
| 3 | Sì per la fluidità | 1.000 righe virtuali: mediana 4,2 ms per fotogramma, un picco di 44 ms. Tastiera non provata |
| 4 | Sì | Acrylic reale sopra Mica; prende il focus e si chiude quando torna attiva la finestra principale. Sfarfallio all'apertura non valutato |
| 5 | Sì | Compila con Rust 1.101. 500 righe in 10 `Expander`: mediana 4,2 ms, massimo 4,9. "Settings" compare in inglese: da tradurre |
| 6 | Sì | Vault finto con XPipe 25.4: password lette e scritte nei due sensi, voci modificate e create da entrambe le parti, `shellgate/` intatta dopo modifiche e riavvio. Conflitti simultanei non provati |
| 7 | Sì, con tre canali diversi | Portainer 2.45.6. WebSocket solo per la shell interattiva: perde l'output dei processi brevi e tronca i dati binari. Comandi via `exec/start` nel proxy Docker, file via API archivio: identici byte per byte |

Vincoli emersi sul vault:
- XPipe elimina i campi sconosciuti quando aggiorna una voce: conferma la regola 3.
- Scrivere il JSON con la stessa formattazione di XPipe, altrimenti ogni modifica riscrive l'intero file nella storia git.
- Il ramo è `master`. Le password hanno due strati: quello del vault e uno interno con chiave fissa, che è solo offuscamento.
- `cmd` ignora un `PATH` oltre 8.191 caratteri: i programmi vanno risolti da Shellgate, non da `cmd`.

### 1. Hub, vault e CLI
Percorsi, SSH con bastion, WSL, Docker, lettura del vault XPipe, `~/.ssh/config`, lista e dettaglio, Windows Terminal, `shellgate ls/open/exec`.

Verifica: dal vault esistente apri una shell in un container dietro un bastion, dall'app e dalla CLI.

Stato al 28/12/2026: scritta. Provato dalla CLI un `docker exec` simulato dietro un bastion, con vault e server di prova; dall'app una shell WSL, con il pulsante (via UI Automation) e con Invio. Manca la prova sui server reali. Rimandati alla fase 2: modifica di note e tag, che richiede la scrittura del vault, e pagina Impostazioni. La ricerca filtra l'elenco: il popup Acrylic non è ancora usato.

### 2. Identità, sincronizzazione e workspace
Agenti SSH, 1Password, portachiavi, diagnosi per passaggio e "Riprova da qui"; scrittura del vault, git nei due sensi, conflitti, workspace.

Verifica: una modifica fatta in XPipe arriva in Shellgate e viceversa, senza differenze sulle altre voci. Con 1Password bloccato, l'app indica il passaggio fermo entro il timeout.

Stato al 28/12/2026: scritta.
- Provato con XPipe 25.5 isolato: modifica, creazione ed eliminazione da Shellgate lette da XPipe; una voce aggiunta in XPipe ricevuta da Shellgate insieme a una modifica locale; nessun'altra voce toccata.
- Provato con server SSH in container: password dal vault e da `op` (simulato) attraverso un bastion; un agente che non risponde viene indicato dopo 30 secondi. Il portachiavi è provato solo in lettura e scrittura, non in un accesso completo.
- Provati a schermo modifica, creazione, eliminazione con conferma, scelta su un conflitto, diagnosi.
- Mancano le prove con il repository, i server e 1Password reali.
- `ssh` riceve le password tramite `SSH_ASKPASS`: `shellgate` risponde solo se la domanda nomina utente e host della connessione.
- I riferimenti `op://` valgono solo se scelti su questo PC: quelli scritti nel vault si ignorano e `ssh` chiede la password.
- Una password scelta su questo PC va solo agli `utente@host:porta` mostrati quando la si sceglie. Per un host nuovo o cambiato si ripete `shellgate password`.
- Una voce non può usare connessioni o identità di un altro vault. Fanno eccezione XPipe locale e il clone del suo stesso repository.
- Rimandati: ponte dell'agente verso WSL (fase 5), modifica delle voci cifrate per intero, scelta della password dall'app (ora `shellgate password`). Il popup Acrylic non serve: la ricerca filtra già l'elenco.

### 3. AWS, Kubernetes, Compose e Swarm
Compose e Swarm dalla CLI Docker via SSH, EC2 con SSH e SSM, avvio e arresto, cluster e pod, aggiornamento in background.

Verifica: le 156 istanze compaiono senza bloccare l'interfaccia; si apre una shell in un pod e in un task Swarm su un nodo diverso dal manager.

Stato al 28/12/2026: scritta.
- Provato in laboratorio (Swarm con due nodi, k3s, AWS simulato con 156 istanze): comandi eseguiti in un pod e in un task sul nodo worker, raggiunto attraverso il manager; avvio, arresto, riavvio, scala e aggiornamento dell'immagine; log di container, servizi, stack e pod; eliminazione di voci dalla pulizia.
- Non provati: SSM (manca `session-manager-plugin`), AWS, cluster e Docker reali, `journald` su un sistema con systemd, il segnale di silenzio dopo 30 giorni.
- Ciò che le fonti elencano e il vault non ha compare nell'elenco ma non si scrive nel vault. Le risposte restano in `%LOCALAPPDATA%\shellgate\live`.
- Una fonte si interroga la prima volta solo su richiesta, perché può chiedere un'approvazione; poi ogni 5 minuti, finché risponde e la finestra è attiva.
- Un nodo Swarm si associa a una connessione SSH per indirizzo, poi per nome.
- Senza utente nel vault, per EC2 si usa quello previsto dall'immagine.
- La pulizia propone soltanto: non seleziona nulla da sola e ignora un profilo AWS in cui nessuna istanza del vault esiste.

### 4. File
Due riquadri per SFTP, container, pod, S3 ed EFS; avanzamento, modifica nell'editor locale, sudo.

Verifica: un file cambiato in remoto non viene mai sovrascritto senza conferma. Un trasferimento interrotto non lascia un file parziale al posto dell'originale.

Stato al 28/12/2026: scritta.
- Provato in laboratorio (SSH su Debian e Alpine, container, WSL, S3 simulato): copie identiche in tutti i versi, file e cartelle; rifiuto se il file esiste o è cambiato; chiusura di Shellgate o del server a metà copia senza danni all'originale; `sudo` con proprietario e permessi conservati; modifica con invio automatico e conflitto.
- Provato con Esplora file: trascinamento e copia/incolla nei due sensi, file e cartelle, 1,5 GB identici, annullamento, conferma in produzione.
- Non provati: server, pod e AWS reali, montaggi EFS, varianti BSD, editor veri, programmi diversi da Esplora file.
- Si scrive in un file temporaneo accanto all'originale, che lo sostituisce solo se è completo e se l'originale ha ancora la versione attesa.
- I file remoti offerti ad altri programmi si copiano in `%TEMP%\shellgate` al rilascio o all'incolla, non prima. Occupano quindi il doppio dello spazio durante la copia.
- Limiti: un programma che accetta solo percorsi non riceve file remoti; Shellgate non riceve file virtuali, come gli allegati trascinati da Outlook; il taglia non c'è. Se l'app si chiude durante una modifica, la copia resta in `%LOCALAPPDATA%\shellgate\edit`. ACL e attributi estesi non si conservano. In S3 niente cartelle né rinomina, e al massimo 5000 voci per elenco.

### 5. Repository, tunnel e script
Collegamento a GitHub e GitLab, clone e apertura negli IDE su Windows e WSL, tunnel, ambienti shell e script, installer.
- Tunnel: SSH, container (porta pubblicata o indirizzo interno, dall'host che ha Docker), pod e istanze via Systems Manager; ascoltano solo su `127.0.0.1` e finiscono con il programma, anche se si blocca. Le porte salvate stanno in `shellgate/ports.json`; i servizi di XPipe si leggono soltanto. Provati SSH, container su questo PC e su un host SSH, WSL; non provati pod e Systems Manager.
- Shell: root (`sudo`, o `--user 0` nei container), bash, zsh, fish o sh all'apertura. Gli ambienti shell con comandi iniziali, script o utente restano rifiutati: il formato non è pubblico.
- Script: si eseguono quelli del vault eseguibili o di avvio, dopo averne letto il testo. Da riga di comando serve sempre `--yes`. Non si modificano da qui.
- Più sistemi: la stessa riga di `sh` (PowerShell su questo PC) su 8 sistemi per volta, con due minuti di tempo; senza terminale né domande, quindi `sudo` funziona solo se non chiede la password.
- "Apri ambiente": terminale, ultimo IDE usato se c'è un clone, porte salvate; si apre nel browser solo ciò che risponde come un sito.
- Icone: dal repository (GitHub, GitLab) o da un sito, porta aperta compresa; si scelgono a mano. L'immagine, ridotta a 64 px, sta in `shellgate/icons.json`: gli altri dispositivi non contattano nessuno. Un progetto GitLab privato non dà l'icona, perché la richiesta è senza accesso.
- Ponte dell'agente: in WSL un socket di `systemd` avvia `shellgate agent-relay`, che parla con l'agente del workspace attivo. Niente `socat` né `npiperelay`; le distribuzioni senza `systemd` sono rifiutate. Le shell aperte da Shellgate lo usano da sole, le altre con `SSH_AUTH_SOCK` nel profilo.
- Installer: Inno Setup, per il solo utente e senza amministratore; aggiunge `shellgate` al `PATH`. Non è firmato, quindi SmartScreen avvisa; nessun aggiornamento automatico.

Verifica: lo stesso servizio si clona e si apre da JetBrains, VS Code e OpenIDEA, su Windows e su NixOS. Poi una settimana di lavoro senza aprire XPipe.

Stato al 29/12/2026: scritti repository, cloni e IDE; tunnel, scelta della shell e script; comando su più sistemi, "Apri ambiente" e icone; ponte dell'agente verso WSL e installer. Restano le prove su sistemi veri e la settimana senza XPipe.
- Il collegamento sta nel vault, in `shellgate/repositories.json` (id della connessione, indirizzo), e si sincronizza. Un container eredita quello del suo progetto Compose, un task quello del suo servizio.
- Dove sono i cloni, il sistema scelto per ogni connessione e l'ultimo IDE stanno in `%APPDATA%\shellgate\clones.json`, solo su questo PC. Il sistema predefinito (Windows o una distribuzione WSL) è nelle impostazioni.
- Un clone esistente si collega scegliendo la cartella, anche `\\wsl.localhost\…`; altrimenti viene cercato nelle cartelle dei progetti della home, confrontando i remote. Si clona solo se non c'è.
- Il repository di un container si propone dalla cartella di Compose, dalle etichette OCI o dal nome dell'immagine (ghcr.io, registry.gitlab.com). Il commit in esecuzione si confronta con il clone.
- Provato: collegamento, ricerca e clone su Windows e NixOS da app e CLI; confronto con un progetto Compose vero; apertura di una cartella WSL in VS Code e OpenIDEA. Android Studio riceve la cartella giusta, ma nel profilo di prova non è arrivato ad aprirla.
- Non provati: container su host remoti, servizi Swarm, gli altri IDE JetBrains.

### 6. TUI e MCP
Codice completo. L'abilitazione resta su questo PC (`agents.json`, con il registro `agents.log`), fuori dal vault: chi può scrivere nel vault non deve poterla cambiare. Limite: un agente che può avviare programmi su questo PC può usare `shellgate exec` senza passare da MCP.

Verifica: un agente legge i log di una connessione abilitata, non vede le altre e non scrive senza conferma.

### 7. Vault del team
Verifica: due account e due PC. Nel repository del team, storia compresa, non compare nessun segreto né dato personale di prova. Uno script modificato dall'altro membro non parte senza approvazione.

## Funzioni aggiunte

Approvate il 28/12/2026. Ognuna si completa nella fase indicata.

| Funzione | Origine | Fase |
|---|---|---|
| Esportare gli host in un file incluso da `~/.ssh/config`, per usarli anche in VS Code, JetBrains, `scp` | Nuova | 1 |
| Note e tag | XPipe | 1 |
| Protezione produzione: colore, conferma per le azioni distruttive, MCP in sola lettura | Nuova | 2 |
| Log in diretta di container, pod e `journald`, con filtro | Nuova | 3 |
| Pulizia del vault: istanze terminate, doppioni, host che non rispondono da tempo, con anteprima | Nuova | 3 |
| Trovare da solo il repository di un container (etichette OCI e Compose, o `git remote` nella cartella) e confrontare il commit in esecuzione con il clone locale | Nuova | 5 |
| Icona del progetto da GitHub, GitLab o favicon | Nuova | 5 |
| Apri ambiente: un comando avvia insieme tunnel, shell, IDE e browser di un progetto | Nuova | 5 |
| Comando su più host, con risultati affiancati | XPipe | 5 |

**Più avanti**

- Da XPipe: modelli di connessione, URL `shellgate://`, certificati SSH via Vault/OpenBao, generazione e distribuzione di chiavi, scansione di rete, Wake-on-LAN, multiplexer.
- Nuove: confronto di file e cartelle tra due host, apertura di un database in DataGrip attraverso un tunnel, segnalazione di segreti salvati nel vault personale.

## Cosa resta fuori

| Funzione | Quando riconsiderarla |
|---|---|
| Portainer | Se serve un ambiente che non si raggiunge via SSH: Docker, Compose e Swarm coprono il resto |
| Terminale integrato | Se Windows Terminal limita davvero il flusso |
| RDP e VNC integrati | Mai come client propri; al massimo si avvia `mstsc` in un tunnel |
| macOS e Linux | Dopo la fase 5; `shellgate-core` non deve impedirlo |
| Proxmox, Hyper-V, KVM, VMware, LXD, Podman, Hetzner | Uno alla volta, quando ne usi uno |
| Tailscale, Netbird, Teleport, WireGuard | Se la CLI di sistema non basta |
| Vault XPipe con passphrase utente o ruoli | Se il formato diventa pubblico |
| Agente SSH che custodisce chiavi | Se quelli esistenti non bastano |
| Altri terminali ed editor preconfigurati | Basta un comando personalizzabile |
| Plugin, temi, altre lingue | Non previsti |

## Rischi

1. **Quoting tra shell annidate.** È la parte che XPipe tiene chiusa. Prima Linux/POSIX in remoto; host Windows remoti esclusi all'inizio.
2. **GPUI cambia spesso.** Versioni bloccate, aggiornamenti deliberati, logica fuori dall'interfaccia.
3. **Formato del vault XPipe.** Può cambiare a ogni versione, come nella 24. Prove di andata e ritorno su un vault finto e sola lettura per le versioni non provate.
4. **Agente 1Password.** Shellgate può mostrare il guasto, non ripararlo.

## Deciso

- Nome: Shellgate. Marchi non verificati.
- Componenti: `gpui-winui`.
- EC2 via SSH, e via SSM dove già configurato.
- Solo Windows fino alla fase 5.
- Il vault del team contiene solo riferimenti `op://`, mai segreti.
- Shellgate usa l'agente SSH già in uso, non ne integra uno.
