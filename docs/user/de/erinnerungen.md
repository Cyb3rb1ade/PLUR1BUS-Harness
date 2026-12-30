# Erinnerungen

Die Seite Erinnerungen (`#/memories`) zeigt, was ein Agent gespeichert hat, durchsucht es und sagt dir, ob das Gedächtnis gesund ist. Dieselbe Seite hat auch die Tabs Träume ([traeume.md](traeume.md)) und Medien ([mediensuche.md](mediensuche.md)). Die englische Version dieser Seite ist [../en/memories.md](../en/memories.md).

Die Seite zeigt immer das Gedächtnis eines Agenten. Gibt es mehr als einen Agenten, wählst du oben im Feld **Agent**, wessen Gedächtnis du siehst; die Wahl bleibt erhalten, solange du auf der Seite bleibst. Ohne Agenten gibt es kein Gedächtnis zu zeigen, siehe [agenten.md](agenten.md). Eine kleine Zeile unter dem Titel sagt, ob die Live-Aktualisierung an ist. Ist der Live-Kanal nicht verfügbar, nutze **Aktualisieren**.

## Bereiche

Jede Erinnerungskarte gehört zu einem von drei Bereichen, die als Abzeichen erscheinen:

- **Agent-privat**: Karten gehören diesem Agenten.
- **Arbeitsbereich** und **Nutzer**: Karten liegen in gemeinsamen Pools. Wenn du eine Karte mit `memory share` teilst (siehe unten), entsteht in einem davon eine geteilte Karte.

Eine geteilte Karte zeigt, wer sie geteilt hat und aus welcher Ursprungskarte sie stammt.

## Zustand

Das Feld **Zustand** zeigt, wie bereit die Gedächtnis-Engine ist: **Bereit**, **Nicht bereit** oder **Eingeschränkt** mit dem Grund, den Prozess und seine Laufzeit, den Zustand von Embedder und Reranker (bereit, lädt, wärmt auf, fehlgeschlagen, deaktiviert), das Schema des Speichers und ob eine Migration nötig ist, ob geteiltes Gedächtnis unterstützt wird und die Kartenzahlen pro Bereich. **Archiviert (vergessen)** zählt die Karten, die vergessen wurden. Darf deine Rolle einen Teil nicht lesen, sagt das Feld es und zeigt den Rest.

## Suche

**Erinnerungen durchsuchen** fragt das Gedächtnis so, wie es ein Agent tut. Die Suche ist semantisch, oft hilft eine kurze Formulierung mehr als eine lange. Unter den Ergebnissen zeigt **Warum diese Ergebnisse**, wie die Antwort entstanden ist: die Gesamtzeit, die Phasen, das Größenlimit, gekürzte oder verworfene Blöcke und die Engine-Spur. Welche Karte welche Zeile geliefert hat, steht nicht darin.

## Karten

Die Liste zeigt die Karten des gewählten Agenten mit Zusammenfassung, Bereichs-Abzeichen und Datum. **Nach Thema filtern** grenzt sie ein. Die Liste lädt 20 Karten auf einmal und hört bei 100 auf; ältere erreichst du mit dem Themenfilter. Eine Karte öffnet sich in einer Detailansicht mit dem vollen Text, **Kennung**, **Erstellt**, **Herkunft**, **Epistemischer Status** und bei geteilten Karten **Geteilt von** und **Ursprungskarte**. Eine Karte, die vergessen wurde oder nie existierte, zeigt **Erinnerung nicht gefunden**.

Die Seite liest nur. Um das Gedächtnis zu ändern, nutzt du die Kommandozeile, siehe unten.

## Prüfungen

Schlägt jemand eine Korrektur zu einer geteilten Erinnerung vor, wartet sie unter **Prüfungen** als **Offen**, mit dem Text vorher und nachher und dem Namen des Vorschlagenden. Die Seite listet Vorschläge, kann sie aber weder annehmen noch ablehnen; das geht auf der Kommandozeile.

## Medien

Der Tab **Medien** zeigt den Index für Bilder, Videos und Audio neben dem Textindex: an oder aus, Anbieter, Modell, die Zahlen für indizierte, ausstehende, fehlgeschlagene und nicht unterstützte Elemente und den Fortschritt der Nachindizierung. Owner und Admins können sie pausieren, fortsetzen und eine Neuindizierung starten, wobei du zuerst ein Bestätigungswort tippst. Alle anderen sehen nur den Zustand. Die Einstellungen stehen in [mediensuche.md](mediensuche.md).

## Embedding-Modell und Reranker

Die Gedächtnis-Engine macht aus jeder Erinnerung mit einem **Embedding-Modell** einen Vektor und ordnet mit einem **Reranker**, was eine Suche findet. Welche laufen, steht in `engine.embedding` und `engine.reranker`; ohne Einstellung sind es multilingual-e5-small (MIT, 384 Dimensionen) und BGE-reranker-v2-m3.

Der Einrichtungsassistent (`#/setup`) fragt beides im Schritt **Gedächtnis** ab, direkt nach der Anmeldung und bevor der erste Agent angelegt wird. Er bietet die lokalen Modelle an, die die Gedächtnis-Engine laden kann:

- Embedding: EmbeddingGemma 2 (Apache-2.0, 768 Dimensionen, vorausgewählt), multilingual-e5-small (MIT, 384), Jina v5 Text Nano (768) und Jina embeddings v3 (1024). Beide Jina-Modelle stehen unter CC BY-NC-4.0.
- Reranker: BGE-reranker-v2-m3 (Apache-2.0) und Jina reranker v2 base multilingual (CC BY-NC-4.0).

Ein nicht-kommerzielles Modell braucht die Bestätigung des Owners in einem Dialog und steht für kommerzielle Nutzung nicht zur Wahl. Beim Weitergehen schreibt der Assistent deine Wahl nach `engine.embedding` und `engine.reranker` (nur, was vom laufenden Modell abweicht); die Gedächtnis-Engine startet neu und nutzt sie ab dann. Ein Modell, das läuft, aber nicht in der Liste steht, etwa ein Cloud-Embedding, erscheint als **In Verwendung** und bleibt, solange du kein anderes wählst. `plur1bus 1staid check` meldet unter `models.cache`, ob die gewählten lokalen Modelle schon heruntergeladen sind; sie laden beim ersten Start, der sie braucht.

Das Embedding-Modell lässt sich nur ändern, solange das Gedächtnis keine Daten enthält. Jede Gedächtnistabelle gehört zu dem Vektorraum, in dem sie angelegt wurde, und schon das Anlegen eines Agenten legt seine Tabelle an. Sobald Daten da sind, zeigt der Assistent das Modell in Verwendung und bietet nur noch den Reranker an, und eine Änderung von `engine.embedding` aus der Weboberfläche wird mit `E_CONFLICT`, Grund `embedding-migration-required`, abgelehnt. Bestehende Erinnerungen in ein anderes Embedding-Modell umzuziehen ist eine Re-Embedding-Migration, siehe [reembed.md](reembed.md); `plur1bus config set engine.embedding…` führt sie für dich aus, bis zur Umschaltung auf das neue Modell ([reembed.md](reembed.md#mit-config-set)). Der Reranker hält keine Daten und lässt sich jederzeit ändern.

Ein Gedächtnis, das mit einem nicht-kommerziellen Modell eingebettet ist, behält dessen Lizenzbestätigung: Die Engine lädt das Modell nur damit. Solange ein solches Gedächtnis Daten enthält, bietet der Assistent keine kommerzielle Nutzung an, und das Zurücknehmen der Bestätigung oder die kommerzielle Nutzung wird mit `embedding-migration-required` abgelehnt. Zieh das Gedächtnis zuerst auf ein kommerziell nutzbares Modell um, zum Beispiel EmbeddingGemma 2.

## Auf der Kommandozeile

```sh
plur1bus memory add --agent main "Staging runs on the small database"
plur1bus memory recall --agent main --joined "which database is staging"
plur1bus memory list --agent main --since 7d
plur1bus memory list --agent main --topic staging --limit 10
plur1bus memory show --agent main <id>
plur1bus memory correct --agent main <id> "Staging runs on the large database"
plur1bus memory forget --agent main <id> --yes
plur1bus memory share --agent main <id> --to workspace
plur1bus memory state --agent main
plur1bus memory propose --agent main <shared-id> "Corrected text" --note "Out of date"
plur1bus memory proposals list --agent main --status pending
plur1bus memory proposals accept --agent main <proposal-id>
plur1bus memory proposals reject --agent main <proposal-id> --note "Not correct"
```

- `memory add` speichert eine Erinnerung für einen Agenten, `memory recall` liefert, was zu einer Anfrage passt. `--joined` gibt die Blöcke als einen Text aus.
- `memory list` zeigt die Karten eines Agenten: Kennung, Bereich, wer geteilt hat und die Zusammenfassung. `--topic` lässt sich nicht mit `--since` und `--until` kombinieren. Beide nehmen Epochen-Millisekunden oder einen relativen Wert wie `30m`, `12h` oder `7d`. Ohne Zeit-Option umfasst die Liste die gesamte Historie.
- `memory correct` schreibt eine korrigierte Fassung einer Karte. `memory forget` vergisst eine Karte und gibt den Grabstein (Tombstone) aus, den es geschrieben hat; im Terminal fragt es vorher, in einem Skript übergibst du `--yes`. Die neue Engine (`engine.implementation: rust`) zeigt vorher, welche Karten noch zu derselben Nachricht gehören, und du wählst: nur diese Karte oder die ganze Nachricht. In einem Skript nimmt `--whole-message` die ganze Nachricht. Danach sagt sie, was noch da ist und mit welchem Befehl es geht.
- `memory share --to` nimmt `workspace` oder `user`. Eine als sensibel markierte Karte wird erst geteilt, wenn eine Person bestätigt: Ein Terminal fragt, ein Skript übergibt `--allow-sensitive`, nachdem die Person zugestimmt hat.
- `memory state` gibt die Kartenzahlen pro Bereich und die Tombstones aus.
- Ist das Gedächtnis für den Arbeitsbereich ausgeschaltet, lesen und ändern diese Befehle bei der neuen Engine nichts und nennen den Grund `workspace-policy-disabled`. Nur `memory state` gibt weiter die Zahlen aus.
- `memory propose` schlägt eine Korrektur einer geteilten Karte vor, statt sie zu ändern. `memory proposals list` filtert mit `--status` (`pending`, `accepted`, `rejected` oder `stale`); `accept` und `reject` erledigen einen Vorschlag, `reject` nimmt optional `--note`.
- Der Wechsel auf ein anderes Embedding-Modell hat eine eigene Seite, [reembed.md](reembed.md).

### Wenn `memory add` den Text nicht speichern konnte

Exit-Code 0 heißt nicht in jedem Fall, dass der Text gespeichert ist. Was passiert ist, steht in der Ausgabe:

| Antwort | Was `memory add` tut |
|---|---|
| Kein Core, oder der Core fährt herunter | schreibt den Text ins Journal; der Core holt ihn beim nächsten Start nach |
| Nichts gespeichert: `aborted`, `engine-closed`, `capture-incomplete`, `capture-failed`, `queue-full`, `queue-depth-evicted`, `capture-worker-unavailable`, ein Fehler- oder Speicherdruck-Text oder ein hier nicht genannter Grund | schreibt den Text ins Journal |
| Nichts gespeichert: `not_captured`, `workspace-policy-disabled`, `incognito`, `incognito-unclassifiable` | scheitert mit `E_NOT_AVAILABLE` (Exit-Code 2); es bleibt keine Kopie |
| Nichts gespeichert: `duplicate-turn`, `principal-agent-mismatch` | nichts weiter; erneutes Senden ergäbe dieselbe Antwort |
| Nichts gespeichert und kein Grund (schon bekannt, früher vergessen, nichts Merkenswertes) | nichts weiter |
| Nur ein Teil gespeichert (etwa `capture-incomplete` oder `aborted`) | meldet das; kein Journal |
| Nach `core.capture.waitMs` noch in Arbeit (`pending`) | meldet, dass nichts bestätigt ist; kein Journal |

Ein vorgemerkter Text bleibt im Journal, bis ein Nachholen ihn gespeichert hat oder nichts mehr zu speichern findet.

Ist die Erfassung bewusst ausgeschaltet, bleibt keine Kopie des Textes und er wird nicht nachträglich gespeichert: Füge ihn erneut hinzu, sobald die Erfassung an ist. `not_captured` zählt dazu, weil die Engine nicht sagt, ob die Erfassung aus war oder ob sie aus einem anderen Grund aufgegeben hat, etwa wegen einer Frist. Eine Ausnahme bleibt: Ein Text, der ohne laufenden Core ins Journal kam oder aus einem vorübergehenden Grund abgewiesen wurde, bevor die Engine die Workspace-Einstellung geprüft hat, bleibt im Journal und wird gespeichert, sobald die Erfassung eingeschaltet ist.

Prüfe in den letzten beiden Fällen der Tabelle mit `memory recall` oder `memory list`, bevor du den Text erneut hinzufügst. Sie kommen nicht ins Journal, weil ein späteres Nachholen etwas zurückbringen könnte, das du inzwischen vergessen hast.

Die Gedächtnis-Befehle außer `add` und `recall` sind in der Befehlsreferenz als experimentell markiert. Deine Rolle und deine Rechte am Agenten entscheiden, was du darfst; den Rest lehnt der Server ab.

## Was Vergessen tut

`memory forget` löscht keinen Text. Die Karte wird nicht mehr verwendet. Derselbe Wortlaut wird nicht erneut gespeichert. Anders formuliert kann der Inhalt wieder gespeichert werden.

Hast du mit derselben Nachricht um eine Erinnerung an einen Termin gebeten, bleibt diese Erinnerung bestehen und meldet sich noch mit ihrem Text. Sie ist eine eigene Karte, die du ebenso vergessen kannst.

Stammt die Karte aus einer Nachricht, bleibt diese Nachricht im Protokoll deiner Gespräche. Ob sie noch verwendet wird, hängt von der Engine ab:

- **Bisherige Engine (Voreinstellung):** Träume, Episoden und Hintergrundaufgaben können die Nachricht weiter verwenden.
- **Neue Engine (`engine.implementation: rust`):** Neue Träume, Episoden und Hintergrundaufgaben verwenden sie nicht mehr, auch wenn die Karte nur ein Stück davon war. Eine Episode ist die Zusammenfassung eines Gesprächs. Kam die Nachricht in einer vor, bleibt diese Episode verborgen, bis sie ohne die Nachricht neu gebaut wird. Bei Karten, die du mit einer älteren Version oder mit der bisherigen Engine vergessen hast, sucht die neue Engine die Nachricht nach dem Start im Hintergrund. War die Karte nur ein Stück davon, gilt es erst ab dann, und nur, wenn die Nachricht gefunden wird. Sagst du nach dem Vergessen noch einmal dasselbe, ist das eine neue Nachricht: Die neue Engine verwendet sie wieder, macht daraus aber keine Karte. Konnte sie die ursprüngliche Nachricht nicht sicher zuordnen, bleibt auch die neue verborgen. Frühere Träume, die aus der Nachricht oder der Karte entstanden sind, zeigt die neue Engine nicht mehr, auch wenn nur ein Teil davon daher kam. Das gilt auch für alles, was wiederum aus so einem Traum entstanden ist. Im Tagebuch steht an der Stelle des Traums dann „Eintrag entfernt“. Hast du den Eintrag selbst geändert, bleibt er, wie er ist.

Das bleibt:

- der Text der Karte, in der Datenbank und in einem Archiv auf deinem Rechner,
- dein Chatverlauf und das Protokoll, das das Gedächtnis von deinen Gesprächen führt,
- Backups, auch mit diesem Text. Spielst du ein Backup ein, bleibt vergessen, was vergessen war, auch auf einem neuen Rechner. War es beim Backup noch nicht vergessen oder stammt das Backup von einer älteren Version, kommt es auf einem neuen Rechner zurück,
- geteilte Kopien der Karte, auch von früheren Fassungen; die neue Engine nennt die, die noch gelesen werden können, und den Befehl, der sie zurücknimmt,
- was vorher daraus entstanden ist: Träume samt Tagebuch (die neue Engine zeigt sie nicht mehr, behält den Text aber), gelernte Zeilen zu seinem Ton und Notizen zu wiederkehrenden Themen.

Der Inhalt kann deshalb wieder auftauchen:

- Aus einer langen Nachricht werden oft mehrere Karten: eine mit dem Ganzen und weitere mit Stücken. Vergisst du eine, bleiben die anderen. Die neue Engine nennt sie dir, und mit `--whole-message` vergisst sie alle.
- Derselbe Inhalt kann in einer anderen Nachricht stehen, zum Beispiel in der Antwort des Agenten. Die wird weiter verwendet.
- Träume können ihn in anderen Worten enthalten: bei der bisherigen Engine alle, bei der neuen solche, die aus einer anderen Nachricht mit demselben Inhalt entstanden sind.
- Er kann in der Wissensdatei deines Arbeitsbereichs stehen.
- Er kann aus dem laufenden Gespräch kommen.

## Weiter

- Träume, das Aufräumen des Gedächtnisses im Hintergrund: [traeume.md](traeume.md)
- Gedächtnis in Bildern, Video und Audio: [mediensuche.md](mediensuche.md)
- Embedding-Modell wechseln: [reembed.md](reembed.md)
- Was auf diesem Rechner bleibt: [datenschutz.md](datenschutz.md)
