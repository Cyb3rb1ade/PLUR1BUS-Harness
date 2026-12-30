# Backup und Wiederherstellung

`plur1bus backup` ist [experimentell](../cli.md#plur1bus-backup-create). Dieser Ablauf verwendet ausschließlich die
vorhandenen Befehle `create`, `verify` und `restore`.

## Speicherorte

Das Home-Verzeichnis ist standardmäßig:

| Betriebssystem | Home |
|---|---|
| Linux | `~/.plur1bus` |
| macOS | `~/.plur1bus` |
| Windows | `%LOCALAPPDATA%\PLUR1BUS` |

`--home <PATH>` oder `PLUR1BUS_HOME` wählt stattdessen ein anderes Home. Verwende bei allen Schritten dasselbe Home.
Ohne `--out` schreibt `backup create` das Archiv nach
`<home>/backups/plur1bus-backup-<UTC>.tar.gz`. Ein vorhandenes Ziel wird nie überschrieben. Mit `--out <FILE>` lässt
sich ein anderer, noch nicht vorhandener Zielpfad wählen.

Das Archiv enthält den Memory-Store und SQLite-Datenbanken (durch den Core konsistent kopiert) sowie Konfiguration,
Agents, Skills, Module, Extensions, Katalog, Capture-Journal, Systemjob-Ledger, die privaten Traumtagebücher
(`state/dream-diaries`, nur die `DREAMS.md`) und das Verzeichnis dessen, was vergessen wurde (`state/_tombstones`, siehe
[unten](#vergessene-erinnerungen-nach-einem-restore)) und Bilder, Videos und Anhänge (`media`, siehe
[unten](#bilder-videos-und-anhänge)) und die eigenen Daten der Erweiterungen (`data/ext`, siehe
[unten](#eigene-daten-der-erweiterungen)). Der Secret-Store wird nie gelesen:
Laufzeittokens (`run/`), API-Schlüssel im Schlüsselbund und die verschlüsselte Fallback-Datei sind nicht enthalten.
Secret-Referenzen in `config.json` bleiben unverändert: Namen im Secret-Store, Umgebungs- oder Dateireferenzen und die
vom gepinnten Engine-Vertrag unterstützten strukturierten Referenzen sind keine Secret-Werte. Sie werden beim Restore
bytegleich erhalten; ihr Ziel wird weder gelesen noch mitgesichert. Ein gewöhnlicher String in einem Engine-`apiKey`-Feld
ist dagegen ein Literal; nur die vom gepinnten Resolver ausdrücklich unterstützten `${ENV_NAME}`-Formen sind Referenzen.
Die deklarierte Referenzform und die kanonische Namensrichtlinie entscheiden gemeinsam: Ein eingefügter Schlüssel
(bekannter Token-Präfix, überlanger oder hochentropischer Name) bleibt kein lesbarer Referenzname, sondern wird wie ein
Literal ersetzt. Eindeutige Dateipfade behalten ihre normale Syntax und Länge; ein bloßer schlüsselartiger String im
Datei- oder Exec-Feld bleibt geschützt. Diese Prüfung liest kein Referenzziel.
Anhand der Schema-Metadaten `x-sensitive` ersetzt `create` dort abgelegte Literalwerte durch Platzhalter. Für
konfigurierte, installierte Module gilt zusätzlich deren validiertes `configSchema` aus `module.json`, auch bei
`enabled: false`. Unbekannte String-Werte werden auch ohne installiertes Modul oder ohne Schema ersetzt; öffentliche typisierte Werte bleiben erhalten. Beschädigte oder nicht interpretierbare Metadaten eines installierten, konfigurierten Moduls verweigern das Backup. Bei `x-url-credentials` werden Userinfo sowie alle Query- und Fragment-Werte durch den URI-gültigen Platzhalter `REDACTED` ersetzt; Host, Pfad und Parameternamen bleiben erhalten. Die Live-Datei bleibt unverändert. Das Manifest nennt die ersetzten Konfigurationsschlüssel, niemals
deren Werte, im bestehenden Feld `secrets.note` als versionierte Zeile
`plur1bus.backup.config-redactions/1: ["konfigurations.schlüssel"]`.

Einstellungen unter `engine`, die nur das Schema der Engine kennt, sind meist keine Secrets. `create` entscheidet je Feld:
Werte aus festen Listen (etwa `engine.recall.contextWeighting.mode`), Sprache, Zeitzonen, Zeitpläne, Modellnamen,
Namespaces, die aktive Generation und die Angaben zum Vektorraum (`engine.embedding.revision`, `dtype`,
`normalization`, `prefixScheme` und unter `local` Revision und Präfixe) bleiben stehen. Pfade und Freitext werden ersetzt, ebenso
ein Wert, der nicht in sein Feld passt, zum Beispiel eine Adresse statt eines Modellnamens. `create` und `restore`
nennen auf stderr zu jeder ersetzten Einstellung den Befehl, mit dem du sie neu setzt, und die erlaubten Werte.
Eine ersetzte `engine.embedding.instruction` oder ein eigenes Präfix musst du genau so wieder eintragen, wie es war:
Mit einem anderen Text gilt der Vektorraum als ein anderer, und die Engine lehnt den vorhandenen Speicher ab.

**Erlaubnislisten bleiben im Archiv.** Die IDs von Chats und Personen in `channels.*.allowlist`, `userAllowlist` und
`dmAllowlist` sowie unter `engine.security` sind keine Secrets, und ohne sie erreicht nach einem Restore niemand den Bot.
In der Konfiguration des Archivs stehen damit auch die IDs anderer Personen; ihre Gespräche enthält das Archiv ohnehin.
Bewahre es entsprechend auf.

Kein Platzhalter hält den Start auf, außer unter `engine`, wo die Rust-Engine das Feld nennt. Ein eigener Sprachkatalog
(`voice.local.catalogOverride`) kommt ganz mit oder, wenn einer seiner Texte wie ein Secret aussieht, gar nicht.
**Archive früherer Versionen** haben Platzhalter in den Erlaubnislisten, mit denen nichts startet. `restore` nimmt sie
heraus und nennt die Liste mit ihrem Befehl; bis du sie neu setzt, erhält niemand eine Antwort, der darin fehlt. Hat eine frühere
Version ein solches Archiv schon eingespielt, repariert derselbe `config set`-Befehl die Datei, auch bei laufendem Daemon.

`backup restore` meldet diese Schlüssel ausdrücklich als **„Secret neu eintragen“** (in der englischen CLI:
`Re-enter secret`), auch beim Probelauf und mit `--json` auf stderr; die JSON-Ergebnisstruktur bleibt unverändert.
Ersetzte Engine-Einstellungen, die keine Secrets sind, stehen getrennt davon mit ihrem `plur1bus config set`-Befehl.
Die Rust-Engine startet nicht, solange irgendwo unter `engine` noch der Platzhalter
`backup-redacted-replaced-on-restore` steht, und nennt das Feld. Das gilt auch für ein ersetztes Secret der Engine. **Die
Node-Engine startet trotzdem und nimmt den Platzhalter als Wert.** Archive früherer Versionen können ihn auch an der
Stelle eines Namespace haben: Setze ihn neu, bevor du startest. Sonst findet die Node-Engine die vorhandenen Karten
nicht und legt neue an anderer Stelle ab.
Trage fehlende Literalwerte und URL-Zugangsdaten vor der Nutzung der betroffenen Verbindung erneut ein. Referenzen
benötigen weiterhin ihre Secret-Store-Werte oder sonstigen Ziele auf dem Zielsystem. Für den ersetzten Wert
`channels.telegram.webhook.secret` erzeugt Restore wie bisher einen neuen Zufallswert: Der Telegram-Kanal meldet ihn
beim nächsten Start per `setWebhook` an; der alte Wert wird nicht wiederhergestellt.

Die API-Kontendatenbank `state/api/accounts.db` ist standardmäßig **nicht im Archiv**. Mit
`backup create --include-api-accounts` nimmst du sie ausdrücklich auf, sofern sie vorhanden ist. Sie enthält
Passwort-Hashes (Argon2id), TOTP-Seeds, Backup-Code-Hashes und Hashes persönlicher Tokens. Wer ein solches Archiv
besitzt, kann Hashes offline angreifen und den zweiten Faktor nachbilden. Auch mit Opt-in ist das gewöhnliche Archiv
weder signiert noch verschlüsselt; bewahre es entsprechend geschützt auf. Das
[portable verschlüsselte Backup](../portable-backup.md) wählt die Kontendatenbank für Sicherung und Rückrollen
jeweils ausdrücklich aus.

Der Core kopiert SQLite-Datenbanken weiterhin konsistent in einen privaten Snapshot-Bereich, einschließlich der
Kontendatenbank. Die Auswahl entscheidet erst, welche dieser Kopien ins Archiv gelangen; der Snapshot-Bereich wird
danach entfernt. Ein Restore ohne Konteneinheit lässt die vorhandene Kontendatenbank des Ziels samt
`-wal`-, `-shm`- und `-journal`-Dateien unverändert. Fehlt die Kontendatenbank in der Quelle, gilt das auch bei gewähltem
Opt-in. Lege den Engine-Store getrennt von diesem Kontenpfad ab: `create` verweigert überlappende Pfade,
auch über Symlinks oder Junctions.

Ein externes Obsidian-Vault ist nicht Teil des
Backups. Ist `config.json` kein gültiges JSON oder enthält es wiederholte Objektschlüssel, bricht `create` mit
`config-unreadable` ab, statt die Datei ungeprüft zu archivieren; `plur1bus 1staid repair` stellt sie wieder her.

Dateirechte: Das Manifest hält die Rechte der Quelldateien fest (ein ausführbares Skill-Skript bleibt für den Besitzer
ausführbar). Beim Restore bleiben nur die Rechte des Besitzers erhalten, nichts wird breiter; `<home>/backups/` und
`pre-restore-<id>/` sind `0700`.

### Bilder, Videos und Anhänge

`create` nimmt `<home>/media` standardmäßig mit: erzeugte Bilder und Videos, Anhänge aus Kanälen, die Zuordnung zu Agent
und Person und `preferences.json`. Der Bestand ist auf 1 GiB begrenzt, um so viel kann ein Archiv größer werden. Mit
`--no-media` bleiben sie draußen. Aufträge (`media/jobs`, mit Prompts und Kopien der Referenzbilder) und Zwischenstände
kommen nie mit.

* **Nur 30 Tage:** Der Core löscht jedes Medium 30 Tage nach seiner Entstehung, auch ein eingespieltes. Aus einem älteren
  Archiv verschwinden sie beim ersten Start wieder. Willst du ein Bild behalten, kopiere es aus dem Home heraus.
* **Kein zweiter Platzbedarf:** Bis das Archiv fertig ist, zeigen harte Links auf die Dateien. Wo das nicht geht, wird
  kopiert. Reicht der Platz für die Medien am Ziel nicht, bricht `create` mit `insufficient-disk` ab, bevor es das Archiv
  beginnt. `restore` rechnet mit allem, was es entpackt. Beide lassen nichts Halbes liegen.
* **Während der Sicherung gelöscht:** Das ist kein Fehler; die Ausgabe nennt die Anzahl. Was da ist und sich nicht lesen
  lässt, hält den Rest nicht auf, steht als Warnung auf stderr und als `media.unreadable` in der JSON-Ausgabe.
* **Links** werden nicht verfolgt. Ist `media` selbst ein Link, kommt nichts davon ins Archiv.
* **Einspielen:** Der vorhandene Ordner wandert als Ganzes nach `pre-restore-<id>/`. Ein Archiv ohne Medien lässt ihn, wie
  er ist, und `restore` sagt es auf stderr.
* **Vergessen:** `memory forget` löscht kein Bild. Im Home ist es nach 30 Tagen weg, in einem Archiv bleibt es.

### Eigene Daten der Erweiterungen

`create` nimmt `<home>/data/ext` standardmäßig mit: was Module, Kanäle, Skills und MCP-Server für sich selbst ablegen. Ohne
diese Daten gehen sie bei einem Umzug verloren, denn niemand kann sie neu beziehen.

* **Das Archiv ist nicht verschlüsselt.** Eine Erweiterung kann dort Tokens und andere Zugangsdaten ablegen, die der Harness
  nicht erkennt und deshalb auch nicht ersetzt. Bewahre das Archiv entsprechend auf, nimm das
  [portable verschlüsselte Backup](../portable-backup.md) oder lass die Daten mit `--no-extension-data` weg.
* **Während der Sicherung geschrieben:** Erweiterungen arbeiten weiter. Eine SQLite-Datenbank kommt vollständig mit, auch was
  noch in ihrer `-wal`-Datei steht. Von einer Datei, die nur wächst, kommt der Stand vom Beginn. Was sich ständig anders
  ändert oder nicht lesen lässt, bleibt draußen und bricht die Sicherung nicht ab. Eine Warnung auf stderr und
  `extensionData` in der JSON-Ausgabe nennen die Anzahl und die Erweiterungen, `verify` und `restore` ebenfalls. Halte die
  Erweiterung an (`plur1bus module stop <name>`) und wiederhole die Sicherung, wenn du die Dateien brauchst.
* **Links und Sonderdateien** kommen nicht mit. Keine Datei ist nach dem Einspielen ausführbar.
* **Platz:** Die Daten werden erst ins Home kopiert. Reicht der Platz dafür nicht, bricht `create` mit `insufficient-disk`
  ab, bevor es etwas schreibt.
* **Namen eines anderen Systems:** Kann dieser Rechner einen Dateinamen nicht haben, etwa `a?b` unter Windows, oder nicht
  neben einem anderen, der sich nur in Groß- und Kleinschreibung unterscheidet, bleibt die Datei im Archiv. `restore` nennt
  die Anzahl und die Erweiterungen, auch beim Probelauf. Das gilt nur für `data/ext`; überall sonst bricht `restore` ab,
  bevor es etwas ändert.
* **Einspielen:** Der vorhandene Ordner wandert als Ganzes nach `pre-restore-<id>/data/ext`, auch die Daten von
  Erweiterungen, die das Archiv nicht kennt. Von dort kannst du sie zurückkopieren. Ein Archiv ohne diese Daten lässt den
  Ordner, wie er ist.

### Was in keinem Archiv ist

`create` (auch mit `--dry-run`), `verify` und `restore` nennen diese Orte, wenn dort etwas liegt, und
`uninstall --purge` nennt sie, bevor es löscht:

| Ort | Inhalt | Was tun |
|---|---|---|
| `data/ext/<name>`, nur mit `--no-extension-data` oder in Archiven früherer Versionen | eigene Daten der Erweiterungen | selbst kopieren |
| `mcp/<name>` | installierte MCP-Pakete | auf dem neuen Rechner neu installieren |
| `state/_proposals` | offene Änderungsvorschläge zu geteilten Karten | vorher entscheiden |
| `state/tool-results`, `state/subagent-results` | volle Ergebnisse, von denen der Chatverlauf nur einen Auszug hat | bei Bedarf kopieren |
| `state/worktrees` | Arbeitsbäume externer Agenten | Arbeit vorher committen |
| `capability-calibration.json` | eigene Abstimmung der Werkzeugauswahl | selbst kopieren |

### Archivformat

Seit den Traumtagebüchern und dem Verzeichnis des Vergessenen ist das Format `plur1bus.backup/2`, mit Medien
`plur1bus.backup/3`, mit eigenen Daten der Erweiterungen `plur1bus.backup/4` und mit einer Aufzeichnung dessen, was
zurückgenommen wurde, `plur1bus.backup/5`. Ohne all das bleibt es bei 2, damit die vorige Version das Archiv lesen kann. Archive im Format 1
lassen sich weiter prüfen und einspielen. Eine ältere CLI lehnt ein neueres Format mit `unsupported-format` ab
(„archive format 3 is not supported (this binary reads 1 to 2); a newer plur1bus wrote it: update this one first“), bevor
sie etwas ändert: Aktualisiere sie zuerst.

## Backup erstellen und prüfen

`create` benötigt einen laufenden Core. Das gilt unter Linux, macOS und Windows gleichermaßen; bei einer installierten
Systemdienst-Registrierung steuert `daemon` den Supervisor.

1. Optional zuerst prüfen, was archiviert würde. Dieser Probelauf schreibt nichts:

   ```sh
   plur1bus backup create --dry-run
   ```

2. Backup erstellen:

   ```sh
   plur1bus backup create
   ```

   Für einen bestimmten Zielpfad:

   ```sh
   plur1bus backup create --out "/pfad/zum/ziel/backup.tar.gz"
   ```

   Wenn API-Konten mitgesichert werden sollen, verwende das Opt-in:

   ```sh
   plur1bus backup create --include-api-accounts --out "/pfad/zum/ziel/backup-mit-konten.tar.gz"
   ```

   Ohne Bilder, Videos und Anhänge:

   ```sh
   plur1bus backup create --no-media
   ```

   Ohne die eigenen Daten der Erweiterungen:

   ```sh
   plur1bus backup create --no-extension-data
   ```

   Unter PowerShell beispielsweise:

   ```powershell
   plur1bus backup create --out "D:\Backups\backup.tar.gz"
   ```

3. Den vom Befehl ausgegebenen Archivpfad notieren und das Archiv prüfen:

   ```sh
   plur1bus backup verify "/pfad/zum/backup.tar.gz"
   ```

   `verify` prüft Manifest, Einträge und SHA-256-Prüfsummen. Nur bei erfolgreicher Prüfung das Archiv für eine
   Wiederherstellung verwenden. Kopiere es anschließend zur Aufbewahrung auf ein separates Backup-Medium.

## Wiederherstellen

Restore ersetzt oder entfernt die im Plan aufgeführten Einheiten. Der Core und der Supervisor für dieses Home müssen
gestoppt sein. `restore` prüft das Archiv vor dem Anwenden und bewahrt ersetzte Daten unter
`<home>/backups/pre-restore-<id>/` auf. Bei einem Fehler wird der vorherige Zustand zurückgesetzt.

Während Entpacken, Austausch und einem möglichen Rollback hält Restore die vorhandenen Writer-Sperren:
`state/core.lock` für Core und Import sowie `run/supervisor.lock` und `run/engine.process.lock` für die Rust-Prozesse.
Dadurch kann auch nach der ersten Prüfung kein solcher Writer dazwischen starten. Eine belegte Sperre führt zu
`E_LOCKED` mit `reason=core-running`; Holder-Zeilen, Engine-Nonces und PID-Dateien bleiben unverändert.
In einem frischen Home entstehen drei leere Lock-Dateien. Sie bleiben nach dem Vorgang bestehen, damit jeder
spätere Prozess dieselbe Datei sperrt. Ein Prozessabbruch gibt die gehaltenen Betriebssystem-Sperren frei.

Der abgeleitete LLM-Ergebnis-Cache unter `store/llm-result-cache-v1` ist kein Bestandteil neuer Archive.
Bei älteren Archiven werden seine Dateien weiterhin auf Größe und Prüfsumme geprüft, aber nicht wiederhergestellt.
Gleichnamige Dateien in Agenten-Workspaces sind davon nicht betroffen. Ein Dry-run oder abgelehnter Restore leert
den aktuellen Cache nicht; nach erfolgreichem Austausch liegt der bisherige Cache nur noch im Pre-Restore-Verzeichnis.

1. Supervisor und Core stoppen:

   ```sh
   plur1bus daemon stop
   ```

   Das gilt auf Linux, macOS und Windows. Bei einem eigenen Home dieselbe `--home <PATH>`-Angabe wie bei den
   übrigen Befehlen verwenden. Vor dem Fortfahren den Status prüfen:

   ```sh
   plur1bus daemon status
   ```

2. Mit dem Archivpfad aus Schritt 3 den Plan ansehen. `--dry-run` ändert nichts:

   ```sh
   plur1bus backup restore --dry-run "/pfad/zum/backup.tar.gz"
   ```

3. Den Plan prüfen und Restore ausführen:

   ```sh
   plur1bus backup restore "/pfad/zum/backup.tar.gz" --confirm
   ```

   Ohne `--confirm` zeigt der Befehl nur den Plan und ändert nichts, auch auf einem Terminal. `--yes` bleibt als
   Alias für die ausdrückliche Bestätigung erhalten:

   ```sh
   plur1bus backup restore "/pfad/zum/backup.tar.gz" --yes
   ```

   PowerShell-Beispiel:

   ```powershell
   plur1bus backup restore "D:\Backups\backup.tar.gz" --yes
   ```

   `--force` ersetzt keine Bestätigung. Mit `--confirm --force` werden unter einer ausdrücklichen Warnung lediglich
   die Endpoint-Prüfungen übersprungen; belegte Writer-Sperren führen weiterhin zur Ablehnung. `--dry-run` hat auch
   zusammen mit `--confirm` Vorrang und wendet nichts an.

4. Nach erfolgreichem Restore den Dienst wieder starten und den Zustand kontrollieren:

   ```sh
   plur1bus daemon start
   plur1bus daemon status
   plur1bus 1staid check
   ```

   Falls eine Store-Migration erforderlich ist, beachte die [CLI-Anleitung zu `admin migrate`](../cli.md#plur1bus-admin-migrate):
   der Befehl benötigt die aktuelle und die Ziel-Schema-Version als `--from` und `--to`. Die ersetzten Dateien
   bleiben im genannten `pre-restore`-Verzeichnis.

### Freigaben gelten nur hier

**Spiel nur Archive ein, denen du vertraust.** Wer dem Bot schreiben darf und wohin Anfragen gehen, etwa die Adressen der
Anbieter, steht in der Konfiguration des Archivs und gilt nach dem Einspielen. Die Regeln hier betreffen nur, was starten
darf und welche MCP-Server ein Secret bekommen.

Ein Archiv ist nicht signiert. Was es über Freigaben sagt, zählt deshalb nicht; entscheidend ist, was in dem Home, in das
du einspielst, schon erlaubt war, jetzt oder vor einem früheren Restore (`pre-restore-<id>/`).

| Im Archiv | Nach dem Einspielen |
|---|---|
| Modul oder Kanal, hier schon erlaubt und derselbe Code | unverändert |
| Modul oder Kanal, das mit dieser Version ausgeliefert wird | an, in der Fassung dieser Version |
| jedes andere Modul, jeder andere Kanal aus einer Erweiterung | da, aber aus |
| MCP-Server | Es bleiben die, die hier installiert sind. Fehlende installierst du neu; die Pakete liegen im Archiv |
| Befehle und Vertrauen für selbst eingetragene MCP-Server (`providers.mcp.allowedCommands`, `trust`) | wie hier, nicht wie im Archiv |
| Selbst eingetragener MCP-Server mit einem Programm (`stdio`), hier unter demselben Namen mit demselben Programm bekannt | Er startet, was er hier startet: Argumente, Umgebung und Ordner sind die von hier |
| dasselbe, hier nicht bekannt | Ist das Programm hier nicht erlaubt, bleibt der Eintrag stehen und startet nicht. Ist es erlaubt oder ein Pfad, kommt der Eintrag nicht mit |
| Selbst eingetragener MCP-Server mit einer Adresse (`http`) und `authSecret` | Der Eintrag kommt mit. `authSecret` nur, wenn dieses Home den Server unter demselben Namen und derselben Adresse kennt, und dann das von hier: Der Core schickt dieses Secret an die Adresse |
| Andere Einstellungen, die ein Programm nennen: `auth.openai.federated`, `providers.openaiVoice.federated`, `media.adapters.coreml.binary`, `containers.image` | wie hier, als Ganzes; hier nicht gesetzt: nicht übernommen |
| Skills | unverändert; ihre Skripte brauchen weiterhin eine Freigabe |

Eingebaute Kanäle wie Telegram gehören zum Harness und laufen weiter. Im selben Home mit demselben Stand ändert sich
nichts. Sonst nennt `restore`, auch beim Probelauf, was aus ist, mit den Befehlen: `plur1bus plugin enable <name>`, für
MCP-Server vorher `plur1bus plugin install '<home>/extensions/cache/<sha256>.p1x'`. Sieh dir jede Erweiterung an, bevor
du sie einschaltest. Was aus der Konfiguration nicht mitkommt, steht ebenfalls da, mit Namen und Grund.

Kann `extensions/state.json` hier nicht gelesen werden, gilt nichts als erlaubt; `restore` nennt den Grund und läuft
durch. Angefangene Installationen aus einem Archiv werden nicht fortgesetzt.

### Auf einem anderen Rechner

Der Secret-Store ist in keinem gewöhnlichen Archiv. `restore` nennt am Ende, was fehlt, mit dem Befehl dazu, auch beim
Probelauf. `secret set` und `login` brauchen einen laufenden Core, also zuerst `plur1bus daemon start`.

| Es fehlt | Folge | Befehl |
|---|---|---|
| Token und Schlüssel, die die Konfiguration beim Namen nennt, etwa das Bot-Token | Der Kanal oder Anbieter ist nicht verbunden | `printf %s "$SECRET" \| plur1bus secret set channels.telegram.botToken` |
| Anmeldungen bei Anbietern | Kein Agent antwortet | `plur1bus login <anbieter>` |
| `approvals.chain-key.v1` und `approvals.signing-key.v1` | Der neue Core legt andere an. Alle Freigaben sind ausgesetzt, neue nicht möglich | siehe unten |

Die beiden Schlüssel der Freigaben übernimmst du vom alten Rechner und startest danach neu:

```sh
plur1bus secret get approvals.chain-key.v1 --reveal                         # alter Rechner
printf %s "$SECRET" | plur1bus secret set approvals.chain-key.v1            # neuer Rechner
plur1bus daemon restart                                                     # wenn beide gesetzt sind
```

Gibt es den alten Rechner nicht mehr, verschiebe bei gestopptem Daemon `<home>/state/approvals.sqlite` an einen anderen
Ort. Anfragen und dauerhafte Erlaubnisse beginnen dann von vorn. Danach meldet `plur1bus approval verify`, dass alles
stimmt. Das [portable verschlüsselte Backup](../portable-backup.md) nimmt die Secrets mit.

### Neo nach einem Restore (Rust-Engine)

Journale, Episoden, Einbettungen und Aufnahmen, die beim Backup noch offen waren, laufen nach dem Einspielen weiter, auch
in einem anderen Heim. Die Engine erkennt den Store an einer Zufalls-ID, die mitkopiert wird (`root-id.json` in `_neo` und
in `_capture-admissions`), nicht mehr am Ort auf der Platte. Ein Backup von vor dieser ID wird beim ersten Start
übernommen, ebenso ein Store, in dem Neo seit einem früheren Restore stillsteht. Was in der Zwischenzeit nicht
aufgezeichnet wurde, trägt die Engine nicht nach.

* **ID verloren oder beschädigt:** Die Engine legt keine neue an, sondern lehnt die Arbeit an diesem Store ab
  (`root-id-missing`, `root-id-damaged` im Log). Offenes wartet. Core stoppen und `root-id.json` aus dem Backup
  zurücklegen; ohne Backup hilft [`engine-stores.md`](../engine-stores.md), „A root is known by its ID“.
* **Schreibsperre:** Die Sperre eines Neo-Arbeitsbereichs (`.neo-write.lock`) kommt nicht mehr ins Backup, und `restore`
  lässt sie aus älteren Archiven weg.
* **Arbeitsbereichsschlüssel fehlt:** Archive älterer Versionen enthalten Daten, aber manchmal nicht, unter welchem Schlüssel
  ihr Agent arbeitet. In einem Home mit anderem Pfad sind geteilte Karten, Erinnerungen und Journale dann unsichtbar.
  `restore` fragt deshalb am Ende die Rust-Engine und nennt auf stderr den fertigen Befehl
  `plur1bus memory workspace-key set …`. Führe ihn **vor dem ersten Start** des Core aus, sonst wird Neues getrennt davon
  abgelegt. Gibt es mehrere Möglichkeiten, zeigt `plur1bus memory workspace-key show` sie. `restore` setzt nie selbst
  etwas. Antwortet die Engine nicht binnen 20 Sekunden oder fehlt sie, gelingt das Einspielen trotzdem, mit einem Hinweis.
* **`unsafe-path`:** `create` scheiterte gelegentlich damit, wenn während der Kopie ein Ordner verschwand, meist diese
  Sperre. Das zählt jetzt wie eine verschwundene Datei. Links und ausgetauschte Ordner lehnt `create` weiter ab.

### Vergessene Erinnerungen nach einem Restore

Die Tombstone-Registry (`<home>/state/_tombstones/<agent>.jsonl`, Geschwister des Stores) hält fest, was vergessen wurde.
Ein Archiv im Format 2 enthält sie immer, auch wenn sie leer ist. `restore` ersetzt sie nie, sondern **ergänzt** die
vorhandene (im Plan `merge`): So kommt auf einem neuen Rechner nichts Vergessenes zurück, und was nach dem Backup
vergessen wurde, bleibt ebenfalls vermerkt. Das gilt auch für Registries, die eine frühere Konfiguration im Store selbst
hinterlassen hat.

Daneben liegt `<agent>.withdrawn.log`, sobald jemand etwas zurückgenommen hat, dessen Text wieder gespeichert werden darf:
eine geteilte Kopie oder einen Import. Dafür gilt dasselbe. Ein Archiv mit einer solchen Datei hat Format 5; ältere
Versionen von `plur1bus` lehnen es als zu neu ab.

* **Zeilen:** Die vorhandenen Zeilen bleiben Byte für Byte und in ihrer Reihenfolge, fehlende kommen dahinter. Dasselbe
  Archiv noch einmal einzuspielen, fügt nichts hinzu.
* **Verschiedener Stand derselben Löschung:** Im Zweifel bleibt es vergessen. `committed` gilt immer; `failed` aus dem
  Archiv ändert an einer hier bekannten Löschung nichts. Ist ein Versuch im Archiv noch offen und hier gescheitert, ist
  er wieder offen, weil die Karte aus dem Archiv kommt; die Engine klärt ihn beim Start. Haben beide Seiten verschiedene
  Nachrichten oder Träume dazu gefunden, nennt eine letzte Zeile alle.
* **Reihenfolge:** `create` kopiert die Registry als Letztes, `restore` ergänzt sie vor dem ersten Austausch. Bei einem
  Abbruch ist höchstens zu viel verborgen, nie zu wenig. Ein zurückgerollter Restore nimmt die Ergänzung zurück; bleibt
  dabei etwas aus dem Archiv liegen, bleibt auch sie.
* **Beschädigte Registry:** `create`, `verify` und `restore` lehnen mit `tombstones-damaged` ab und nennen Datei und Zeile.
  Es wird nichts geändert. Nur eine letzte Zeile, deren Schreiben unterbrochen wurde, zählt nicht: `create` lässt sie weg,
  `restore` legt sie wie die Engine in `<agent>.corrupt.log` ab.
* **Ein Backup von vor dem Vergessen** weiß davon nichts. Auf dem alten Rechner hält dessen Registry es weiter verborgen, auf
  einem neuen kommt es zurück.
* **Archive im Format 1** wissen nichts davon. Hat auch das Ziel keine Registry, warnt `restore` (auch beim Probelauf auf
  stderr): **Vergessene Nachrichten, Episoden und Träume können zurückkommen.** Vergiss sie dann erneut, oder erstelle auf dem
  alten Rechner mit dieser Version ein neues Backup.
* **Vertraulichkeit:** Die Registry enthält keinen Text, aber Fingerabdrücke (SHA-256) der vergessenen Texte. Der
  Fingerabdruck eines kurzen Textes lässt sich durch Ausprobieren erraten. Das Archiv enthält die vergessenen Texte in den
  Datenbanken ohnehin noch; bewahre es entsprechend geschützt auf.

Fehlt ein Tagebuch im Archiv, bleibt ein am Ziel vorhandenes unberührt. Enthält das Archiv eines, wird das vorhandene wie
jede andere Einheit nach `pre-restore-<id>/` verschoben. Einträge vergessener Träume nimmt die Engine nach dem Start wieder
heraus.

`create` und `restore` lassen `.plur1bus-authority/legacy-exports` im Store weg. Dort legt ein Plugin Klartextkopien aus einem
Obsidian-Vault ab, und keine Aufzeichnung sagt, was davon vergessen wurde.

Der Marker bleibt trotzdem nötig, für das, was nach dem Backup oder währenddessen vergessen wurde. Die wiederhergestellten Store-Zeilen sind aber der Stand des Backups, eine danach vergessene Erinnerung ist in
ihnen wieder aktiv. Deshalb legt `restore` vor dem Austausch die Marker-Datei `<home>/state/.restore-reapply-tombstones`
an (ein fehlgeschlagener, zurückgerollter Restore entfernt sie wieder). Beim Start der Rust-Engine spielt sie beide
Aufzeichnungen unter ihrer Writer-Sperre vor dem Öffnen ihres Sockets ein, in allen Namensräumen und Generationen des Stores.
Geschlossen werden die genannten Karten und Kopien, frühere Fassungen, zusammengeführte Quellen, eigene geteilte Kopien und
Karten mit denselben Worten, die beim Vergessen schon zur Seite gelegt waren. Der Marker fällt erst nach
vollständiger Verifikation weg. Bei einem Fehler bleibt die Engine bis zum nächsten Start unverfügbar und der
Marker erhalten. Das Erfolgslog enthält nur die Anzahlen der verarbeiteten Zeilen.

Ist eine der Aufzeichnungen beschädigt oder fehlen Zeilen, die der Store schon kannte, startet die Engine, liest aber nichts:
Jede Anfrage scheitert mit `deletion-records-unverified`, das Log nennt die Datei oder das Verzeichnis, und der Marker bleibt.
Liegt sie wieder an ihrem Platz, öffnet die nächste Anfrage den Store ([`errors.md`](../errors.md)).

**KNOWN GAP (Node):** Die gepinnte Node-Engine liefert `lib/tombstone-reapply.js` noch nicht (Engine-PR #259). Solange sie fehlt, bleibt
der Marker liegen, der Core startet trotzdem und warnt bei jedem Start, dass nach dem Backup vergessene Erinnerungen
wieder recallbar sein können. Einen harness-seitigen Recall-Filter über die Registry gibt es nicht. Nach dem Anheben des
Engine-Pins erledigt der nächste Start das Einspielen von selbst; der Test `KNOWN GAP: the pinned engine does not ship
lib/tombstone-reapply.js yet` (`packages/core/test/restore-reapply.test.ts`) wird dann rot und erinnert daran, diesen
Absatz und den Test zu entfernen. Bis dahin lässt sich das Einspielen bei gestopptem Core von Hand ausführen:
`node scripts/reapply-tombstones.mjs --apply --base-db-path <home>/state/lancedb` aus dem Engine-Paket
(`@cyb3rb1ade/plur1bus-memory`); endet es ohne Fehler, kann der Marker gelöscht werden.

### Pre-Restore-Kopien begrenzen (`--keep N`)

Ohne Zusatz bleibt jede Pre-Restore-Kopie `<home>/backups/pre-restore-<UTC>-<8 Hex>/` dauerhaft liegen. Mit
`plur1bus backup restore <FILE> --confirm --keep N` (N ≥ 1, sonst Aufruffehler vor jeder Änderung) bleiben nach einem
vollständig gelungenen Austausch nur die N neuesten Kopien; die eben erzeugte zählt mit und wird nie entfernt.
Sortiert wird nach dem Zeitstempel im Namen, dann nach dem Namen. Kandidaten sind ausschließlich echte Verzeichnisse
direkt unter `backups/` mit genau diesem Namensmuster; Symlinks, Dateien, Archive (`plur1bus-backup-*.tar.gz`) und alle
anderen Namen werden nie angefasst. Ist `<home>/backups` selbst ein Symlink (zum Beispiel auf eine andere Platte, die
sich mehrere Homes teilen), löscht `--keep` dort nichts und warnt auf stderr. Ersetzt ein Restore nichts (leeres Home),
entsteht keine eigene Kopie; dann bleiben die N neuesten vorhandenen.

* Nichts wird gelöscht bei `--dry-run`, nach einem Fehler oder Rollback und **solange ein früherer Restore noch nicht
  durch den Core-Start abgeschlossen ist**: Existierte `state/.restore-reapply-tombstones` schon vor diesem Restore, bleiben
  alle älteren Kopien liegen und auf stderr steht eine Warnung.
* Ein Fehler beim Löschen ist eine Warnung auf stderr. Exit-Code und Erfolg des Restores bleiben.
* Die JSON-Ausgabe `backup.restore/1` ist mit und ohne `--keep` identisch; Meldungen erscheinen nur auf stderr.

### Abgebrochener Restore (ohne Journal)

Die Rust-CLI führt **kein Restore-Journal**. Wird der Restore-Prozess hart beendet (SIGKILL; getestet), gilt unten
Folgendes. Für einen Stromausfall oder Absturz des Rechners ist das **nicht getestet und nicht zugesagt**: Dateiinhalte
werden synchronisiert, Verzeichnis-Renames und das Anlegen des Markers aber nicht per `fsync` auf das Verzeichnis;
Reihenfolge und Dauerhaftigkeit hängen vom Dateisystem ab.

* **Kein Datenverlust:** Jede Einheit liegt vollständig am Live-Ort (alt oder neu) oder vollständig unter
  `backups/pre-restore-<id>/<Ziel>`; noch nicht platzierte Einheiten liegen vollständig im Staging `<home>/.restore-<id>`.
* **Marker:** `state/.restore-reapply-tombstones` wird nach dem Entpacken und vor dem ersten Austausch angelegt. Ein Kill
  beim Entpacken lässt keinen Marker zurück (und noch nichts Ersetztes); jeder spätere Schnitt hinterlässt ihn.
* **Sperren:** Betriebssystem-Sperren gehen mit dem Prozess unter; ein neuer Lauf wird nicht blockiert.
* **Konvergenz:** Dasselbe `backup restore --confirm` mit demselben Archiv wiederholen. Es endet im selben Dateizustand
  wie ein ungestörter Lauf; der Marker bleibt bestehen. Ein `--keep` im Wiederholungslauf löscht dann nichts (der Marker
  existierte schon) und warnt.

**KNOWN GAP:** Ein unterbrochener Restore wird beim nächsten Start nicht erkannt und nicht automatisch zurückgeführt;
das Staging `.restore-<id>` des getöteten Laufs bleibt liegen. Abhilfe ist die Wiederholung des Restores (danach kann das
alte Staging von Hand entfernt werden). Die Tests `crash::a_sigkill_at_every_cut_…` in `crates/plur1bus/tests/backup.rs`
schreiben das für zwölf Schnitte fest.

### Abdeckung der zehn gp5-Restore-Fälle

Quelle: Analysefälle `gp5-restore-gates` (Commit `e396469baa`). Die Fälle beschreiben teils das Node-CLI; die Rust-CLI
hat ein anderes Modell (kein Journal, `--force` umgeht nur Endpoint-Prüfungen, nie die Kernel-Writer-Sperren).
Test-Pfade beziehen sich auf `crates/plur1bus/`.

| # | Fall (Kurzfassung) | Abdeckung | Status |
|---|---|---|---|
| 1 | aktiver Writer verweigert Restore vor jeder Datei-/Staging-Änderung | `tests/backup.rs`: `restore_refuses_while_a_supervisor_answers_for_the_home`, `refused_admission_leaves_no_staging_no_pre_restore_and_the_current_cache` (kein `.restore-*`, kein `pre-restore-*`, kein Byte geändert); `src/backup/writer_guard_tests.rs` | abgedeckt |
| 2 | Writer-Start zwischen Prüfung und Austausch umgeht die Sperre nicht | `writer_guard_tests.rs`: `held_restore_fence_excludes_later_core_supervisor_and_engine_start` | abgedeckt |
| 3 | Standard ist ein Dry-run; Änderung nur mit ausdrücklicher Bestätigung | `tests/backup.rs`: `restore_defaults_to_a_read_only_plan_and_force_never_confirms_it`, `a_dry_run_reports_the_plan_and_changes_nothing` | abgedeckt (Rust-CLI) |
| 4 | `--force` warnt und ersetzt nie die Bestätigung | `tests/backup.rs`: `restore_refuses_while_a_supervisor_answers_for_the_home` (Warnung), `restore_defaults_to_a_read_only_plan_and_force_never_confirms_it` | abgedeckt |
| 5 | neue Snapshots enthalten keine LLM-Cache-Datenbank samt WAL/SHM | Archiv-Seite: `src/backup/manifest.rs` `is_derived_cache`, `derived_cache_tests.rs`; Engine-Create: T7a | verwiesen (Engine-Fassade, T7a) |
| 6 | Legacy-Snapshot mit Cache ist verifizierbar, stellt aber einen leeren Cache her | `derived_cache_tests.rs`: `legacy_archive_is_verified_but_restored_store_has_no_derived_cache`, `discarded_legacy_cache_payload_still_must_pass_its_digest` | abgedeckt |
| 7 | verweigerte/fehlgeschlagene Admission leert den Cache nicht und ändert keine Lease-Metadaten | `derived_cache_tests.rs`: `dry_run_and_failed_restore_preserve_current_cache`; `tests/backup.rs`: `refused_admission_leaves_no_staging_no_pre_restore_and_the_current_cache` (Cache und Lock-Bytes unverändert); `writer_guard_tests.rs` | abgedeckt |
| 8 | jeder Crash-Schnitt erhält Journal-Recovery und Tombstone-Reapply | `tests/backup.rs`: `crash::a_sigkill_at_every_cut_loses_no_data_keeps_the_marker_and_a_repeat_converges` (extract, marker, swap:0–3, swap-after:0–3, absent:0, done). **Ohne Journal:** kein Datenverlust, Marker, Konvergenz bei Wiederholung | abgedeckt in der Form ohne Journal (siehe KNOWN GAP) |
| 9 | Workspace-Quellen und Opt-in-Retention kompatibel; ausstehendes Journal verhindert Purge | Retention: `tests/backup.rs` `keep_*`, `a_marker_from_an_unfinished_restore_blocks_the_purge_and_warns`, `src/backup/retention.rs`; „pending" entspricht hier dem vorhandenen Marker. Workspace-Quellen: Engine-Fassade (T7a) | Retention abgedeckt, Workspace-Quellen verwiesen (T7a) |
| 10 | erfolgreicher Restore startet einen frischen Cache, ohne alte Ausgaben oder weitere Rechte | `derived_cache_tests.rs`, `tests/backup.rs` `restored_files_and_directories_are_private`; „frischer Cache beim Start" liegt außerhalb der CLI | teilweise, Rest verwiesen (Core/Engine) |

## Audit-Beweise gesondert aufbewahren

Das Installationsbackup schließt den gesamten Bereich `<home>/logs/` aus. Es ist daher keine Sicherung von `audit.log`, Audit-Kette, Anker, Pending-Journal oder beiseitegelegten alten Ären und Schreibfragmenten. `backup verify` bestätigt das Archiv gegen sein Manifest; es ersetzt weder `audit verify` noch einen getrennt vom Host aufbewahrten Hash-Pin.

Wenn du Audit-Beweise brauchst, bewahre eine geschützte, konsistente Kopie dieses Bereichs und die zugehörigen Prüfberichte separat auf. Koordiniere dabei laufende Writer, damit Kette und Anker zur selben Aufnahme gehören. Lösche keine `.torn-*`- oder `.pre-reanchor-*`-Dateien, um einen Restore oder eine Prüfung erfolgreich erscheinen zu lassen.

Nach einer Wiederherstellung sind Dienstbereitschaft, Archivprüfung und Audit-Integrität getrennt zu beurteilen. Ein früherer erfolgreicher Prüfzeitpunkt oder ein späteres `state: "ok"` ist kein Nachweis einer unveränderten Historie. Bei Verweigerungen folge dem [Audit-Betriebsablauf](audit-recovery.md); ein Reanchor macht eine neue Ära sichtbar und repariert nicht die Beweislage der alten.

## Typische Fehler

| Meldung oder Grund | Bedeutung und nächster Schritt |
|---|---|
| `create` erreicht den Core nicht (`E_CORE_UNAVAILABLE`) | `create` benötigt den laufenden Core. `plur1bus daemon status` prüfen und den Supervisor bei Bedarf mit `plur1bus daemon start` starten. |
| `create` meldet `config-unreadable` | `config.json` ist kein gültiges JSON mit eindeutigen Objektschlüsseln und kann nicht auf Secret-Werte geprüft werden; das Archiv wird nicht geschrieben. Datei korrigieren oder `plur1bus 1staid repair` ausführen und `create` wiederholen. |
| `create` meldet `config-policy-invalid` | Die eingebetteten oder installierten Modul-Metadaten für die Offenlegung sind ungültig, nicht verfügbar oder nicht unterstützt. Das betroffene `module.json` reparieren beziehungsweise eine intakte Version installieren und `create` wiederholen. |
| `create` meldet `config-not-restorable` | Ein Namespace oder die aktive Generation der Engine hat einen Wert, der nicht ins Archiv darf (kein gültiger Name, oder er sieht wie ein Schlüssel aus). Mit einem anderen Namen fände die Engine nach dem Restore ihre Karten nicht. Das genannte Feld berichtigen und `create` wiederholen. Nennt die Meldung stattdessen einen Fehler dieser Version, bitte mit dem Feldnamen melden. |
| Nach dem Restore startet die Engine nicht und nennt eine Einstellung mit Platzhalter | Das Archiv hat den Wert nicht. Mit `plur1bus config set <Schlüssel> <Wert> --yes` neu setzen. |
| Ziel existiert bereits (`exists`) | Das Ziel wird nicht überschrieben. Einen anderen Pfad mit `--out <FILE>` wählen. |
| Restore meldet `E_LOCKED` / `core-running` | Ein Supervisor oder Core antwortet noch oder der Core-Lock ist belegt. `plur1bus daemon stop` ausführen und sicherstellen, dass kein Prozess für dieses Home mehr läuft. |
| `verify` meldet `archive-corrupt`, `truncated`, `manifest-invalid`, `unsupported-format`, `unexpected-entry`, `checksum-mismatch` oder `missing-entry` | Das Archiv ist beschädigt, unvollständig oder wird nicht unterstützt. Nicht wiederherstellen; eine intakte Kopie verwenden. |
| `create`, `verify` oder `restore` meldet `tombstones-damaged` | Das Verzeichnis dessen, was vergessen oder zurückgenommen wurde, ist an der genannten Stelle nicht lesbar. Ohne sie käme Vergessenes zurück, deshalb wurde nichts geändert. Die genannte Zeile in der Datei reparieren und wiederholen; bei einem Archiv eine intakte Kopie verwenden. |
| `verify` oder `restore` meldet `unsupported-format` mit einer höheren Formatnummer | Das Archiv stammt von einer neueren Version. Zuerst `plur1bus` aktualisieren. |
| Snapshot meldet `source-busy` | Der Store änderte sich während der Snapshot-Erstellung. Erneut versuchen, wenn weniger Schreibaktivität stattfindet. |
| Snapshot, `create` oder `restore` meldet `insufficient-disk` | Der Speicherplatz reicht nicht; `create` und `restore` nennen das Laufwerk. Platz schaffen und erneut versuchen. Bei `create` hilft auch ein anderes Ziel mit `--out`, `--no-media` oder `--no-extension-data`. |
| `create` warnt, dass Medien nicht gelesen werden konnten | Sie sind beschädigt, gehören jemand anderem oder sind Links, und stehen nicht im Archiv. Rechte unter `<home>/media` prüfen. |
| Der Core warnt beim Start vor einem Restore, der noch Tombstones einzuspielen hat | Der Marker `state/.restore-reapply-tombstones` liegt noch, weil die Engine das Einspielen nicht (vollständig) ausführen konnte. Die Warnung nennt den Grund. Siehe „Vergessene Erinnerungen nach einem Restore“. |
| Snapshot meldet `store-outside-home` | Der konfigurierte Store liegt außerhalb des Home-Verzeichnisses; dieser Backup-Befehl verweigert ihn, statt den Pfad zu erraten. |

Weitere Angaben zu Verzeichnissen und Dienststeuerung enthält das [Operations-Handbuch](../user/en/operations.md);
die vollständigen Optionen stehen in der [CLI-Referenz](../cli.md).
