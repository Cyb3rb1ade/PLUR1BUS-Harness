# Schnellstart

Diese Seite führt von null zu einer laufenden Installation mit einem Agenten und einer gemerkten Tatsache. Jeder
Befehl unten existiert in diesem Build (`docs/cli.md` ist die vollständige Referenz); wo dieser Build für etwas
keinen Befehl hat, steht das ausdrücklich da. Mit `--json` geben alle Befehle maschinenlesbare Ausgabe. Die
Schwesterseite ist [operations.md](operations.md); die englische Fassung ist [../en/quickstart.md](../en/quickstart.md).

## 1. Installieren

Du brauchst eine `plur1bus`-Programmdatei für deine Plattform (ein Release-Download oder
`cargo build --release -p plur1bus`, das `target/release/plur1bus` erzeugt). Prüfe, dass sie läuft:

```sh
plur1bus --version
```

Die Datei enthält die Kommandozeile und den Supervisor. Die Node-Laufzeit und den Core installiert `setup` im
nächsten Schritt.

## 2. Erster Start: `setup`

```sh
plur1bus setup
```

`setup` führt neun feste Schritte aus: Zustandsverzeichnis, Node-Laufzeit, Core, mitgelieferte Module, Konfiguration,
Skills, OS-Dienst, Start und ein erstes `1staid check`. Es lädt die festgelegte Node-Laufzeit und den Core herunter
und prüft deren SHA-256-Summen. Gefragt wird nur nach dem Grundlegenden (Id des ersten Agenten, Standard `main`, und
die Einbettungs-Nutzungsklasse). Es ist wiederholbar: Ein Schritt, dessen Ergebnis schon installiert ist, wird
übersprungen.

Nützliche Optionen:

```sh
plur1bus setup --non-interactive --agent main --use-class general --accept-nc-licence
plur1bus setup --no-service
plur1bus setup --profile host
```

- `--non-interactive` fragt nie nach; Antworten kommen aus den Flags und Standardwerten (Agent `main`, Klasse `general`).
- `--accept-nc-licence` akzeptiert eine nicht-kommerzielle Modelllizenz. Nötig nur, wenn du dich für ein CC-BY-NC-Modell
  wie Jina entscheidest; die freizügigen Modelle (EmbeddingGemma 2, multilingual-e5-small) brauchen keine Lizenzentscheidung.
- `--no-service` überspringt den OS-Dienst; der Supervisor wird für diese Sitzung trotzdem gestartet.
- `--profile host` installiert nur Supervisor und Core (für den Hermes-Host-Modus); `full` ist der Standard.

`setup` wählt kein Embedding-Modell. Ohne Auswahl nutzt die Gedächtnis-Engine multilingual-e5-small (MIT, 384 Dimensionen)
mit dem BGE-Reranker; `--non-interactive` schreibt genau das nach `engine.embedding`, wenn noch nichts eingestellt ist, und
ein erneuter Lauf ändert eine bestehende Auswahl nie. Ein anderes Modell wählst du im Einrichtungsassistenten der
Weboberfläche (`#/setup`, Schritt **Gedächtnis**), solange das Gedächtnis noch leer ist, siehe
[erinnerungen.md](erinnerungen.md#embedding-modell-und-reranker).

Wo die Installation liegt: `~/.plur1bus` unter Linux und macOS, `%LOCALAPPDATA%\PLUR1BUS` unter Windows. Mit
`--home <Pfad>` an jedem Befehl oder der Umgebungsvariable `PLUR1BUS_HOME` ändert man das. Siehe
[operations.md](operations.md#verzeichnisse).

Prüfen, ob alles läuft:

```sh
plur1bus daemon status
plur1bus 1staid check
```

`daemon status` zeigt den Zustand von Supervisor und Core; `1staid check` ist schreibgeschützt und meldet jede
Prüfung als `ok`, `warn`, `fail` oder `skip`. Beim allerersten Start kann die Modell-Cache-Prüfung warnen
(„downloads at first warm-up“): Die Einbettungsmodelle werden geladen, wenn der Core sie zum ersten Mal braucht.

## 3. Agent anlegen

`setup` hat den ersten Agenten schon angelegt. Einen weiteren legst du so an:

```sh
plur1bus agent create notes
plur1bus agent list
plur1bus agent status notes
```

Eine Agent-Id passt auf `^[a-z0-9][a-z0-9_-]{0,63}$`. Eine bereits vorhandene Id scheitert mit `E_INVALID_PARAMS`
(reason `agent-exists`). `plur1bus agent remove <id>` entfernt einen Agenten aus dem Register; seine Daten bleiben.

## 4. Erste Unterhaltung

`plur1bus chat` (experimentell) spricht mit einem Agenten: eine Nachricht als Argument oder zeilenweise über stdin bis
EOF. `--agent <id>` wählt den Agenten (Standard: der einzige registrierte), `--session <id>` setzt eine Sitzung fort,
`--no-memory` startet inkognito, sodass nichts vom Chat gemerkt wird:

```sh
plur1bus chat --agent main "Welche Datenbank ist Staging?"
```

Du kannst auch Tatsachen in das Gedächtnis eines Agenten schreiben und sie in jeder späteren Sitzung abrufen:

```sh
plur1bus memory add --agent main "Die Staging-Datenbank heißt orion."
plur1bus memory recall --agent main "welche Datenbank ist Staging?"
```

`memory add` und `memory recall` sind die stabilen Befehle (ADR-016). Ein unbekannter Agent antwortet mit
`E_AGENT_UNKNOWN`. Mehr zu den Gedächtnisbefehlen: `plur1bus memory --help` (list, show, forget, correct, share,
state, propose, proposals).

## 5. Backup und Wiederherstellung

`plur1bus backup` (experimentell) schreibt ein konsistentes Archiv der Installation mit Prüfsummen. `create` braucht
einen laufenden Core; der Secret-Store wird nie gelesen (API-Schlüssel bleiben im Schlüsselbund des Betriebssystems,
`run/` wird nie archiviert, ein in `config.json` stehendes Webhook-Secret wird durch einen Platzhalter ersetzt), aber die
API-Kontendatenbank `state/api/accounts.db` wird mit Passwort-Hashes und TOTP-Seeds archiviert, und das Archiv ist weder
signiert noch verschlüsselt; bewahre es daher geschützt auf:

```sh
plur1bus backup create --dry-run          # zeigen, was archiviert würde, nichts schreiben
plur1bus backup create                    # Standard: <home>/backups/plur1bus-backup-<UTC>.tar.gz
plur1bus backup verify <Archiv>           # Manifest und jede SHA-256; Exit 2 bei einem Archiv, das ein Restore ablehnt
```

SQLite-Datenbanken unter `state/` werden mit der Online-Backup-API von SQLite kopiert, während der Core weiterläuft: Die
Kopie ist konsistent, enthält auch, was noch im Write-Ahead-Log steht, besteht vor dem Archivieren eine
Integritätsprüfung und ist eine einzelne, in sich geschlossene Datei. `-wal`-, `-shm`- und `-journal`-Dateien gehören nie
zu einem Archiv. Ein frisches Home funktioniert wie ein altes; vorher muss nichts gestoppt oder gecheckpointet werden.

Bilder, Videos und Anhänge sind dabei; `--no-media` lässt sie weg. Der Core löscht sie 30 Tage nach ihrer Entstehung, auch
nach einem Einspielen. Die Ausgabe nennt, was in keinem Archiv ist, etwa die eigenen Daten deiner Erweiterungen.

Zum Wiederherstellen: Daemon stoppen, dann `plur1bus backup restore <Archiv>` ausführen (`--dry-run` zeigt den Plan;
ein Skript braucht `--yes`). Der Befehl prüft zuerst, tauscht jede Einheit per Umbenennen ein und behält Ersetztes in
`<home>/backups/pre-restore-<id>/`; bei einem Fehler wird der alte Stand zurückgelegt. Ein übrig gebliebenes
`-wal`/`-shm` neben einer ersetzten Datenbank wandert mit ihr beiseite und kann so nie auf die wiederhergestellte Datei
angewendet werden. Danach den Daemon starten und `plur1bus 1staid check` ausführen. `--out <Datei>` wählt den
Archivpfad; eine vorhandene Datei wird nie überschrieben.

Was du vergessen hast, bleibt auch auf einem neuen Rechner vergessen: Das Archiv weiß davon, und das Einspielen ergänzt, was
der Rechner selbst schon weiß. Archive älterer Versionen wissen es nicht. Dann warnt der Befehl, dass Vergessenes
zurückkommen kann. Umgekehrt kann eine ältere Version neue Archive nicht lesen; aktualisiere sie zuerst.

Automatisch geschieht eines: Ist `config.json` beschädigt, stellt `plur1bus 1staid repair` sie aus der laufenden
Konfiguration oder der neuesten gültigen `config.json.bak-*` daneben wieder her.

## 6. Aktualisieren

`plur1bus update` (experimentell) spielt ein signiertes Release mit Snapshot, Gesundheitsprüfung und automatischem
Rollback ein:

```sh
plur1bus update --check      # mit dem Release-Manifest vergleichen und den Plan zeigen; ändert nichts
plur1bus update              # einspielen (fragt im Terminal nach; ein Skript braucht --yes)
plur1bus update status       # Phase und Ergebnis des letzten Updates, und ob ein Rollback möglich ist
plur1bus update --rollback   # zum Snapshot des zuletzt eingespielten Updates zurückkehren
```

`--channel` (`stable` oder `beta`) wählt den Release-Kanal, `--manifest <Pfad|URL>` ein anderes Manifest als den
signierten Feed des Kanals. Ein Update stoppt den Daemon, sichert Programmdatei, `config.json`, das Installations-
manifest und die Core-Nutzlast (nie den Gedächtnisspeicher), tauscht aus, startet und prüft `--version`, einen
bereiten Core und `1staid check`; bei jedem Fehler wird der Snapshot zurückgelegt. Ein Release, das die Node-Laufzeit
oder den Modulsatz ändert, wird abgelehnt: führe stattdessen `plur1bus setup` aus.

## Weiter

- [providers.md](providers.md): Bei Anbietern anmelden, Modellprofile und Fallback.
- [channels.md](channels.md): Telegram, Discord, Slack, Matrix, Signal und E-Mail anbinden.
- [media.md](media.md): Bilder erzeugen und bearbeiten, mit Cloud-Anbietern oder lokal.
- [operations.md](operations.md): Verzeichnisse, Logs, Dienstverwaltung je Betriebssystem, Aktualisieren, Deinstallieren,
  Shell-Vervollständigung und Fehlersuche.
- [container.md](container.md): die Harness als Container, auf macOS mit Apple Containers oder Docker, und die Sidecars.
- [bestaetigung-betriebssystem.md](bestaetigung-betriebssystem.md): Freigaben, die eine Bestätigung durch Touch ID, Windows
  Hello oder polkit brauchen, und was „nicht verfügbar" bedeutet.
- [lange-gespraeche.md](lange-gespraeche.md): wie lange Sitzungen zusammengefasst werden und welche Einstellungen es gibt.
- [sprachfunktionen.md](sprachfunktionen.md): Sprachauswahl, Modellprofile (schnell und Qualität) und Echtzeiteinstellungen.

