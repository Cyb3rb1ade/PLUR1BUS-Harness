"""Gegenproben (nur Abnahme-Zweig): je Regel eine Aenderung, die sie wegnimmt; der genannte Test muss rot werden."""
import os, re, subprocess, sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
SRC = os.path.join(ROOT, 'crates/plur1bus-engine/src')
OUT = os.path.join(ROOT, 'abnahme-out')


def cargo(label, filt):
    path = os.path.join(OUT, label + '.log')
    with open(path, 'w') as f:
        code = subprocess.run(['cargo', 'test', '--locked', '-p', 'plur1bus-engine', '--lib', '--', filt, '--nocapture'],
                              cwd=ROOT, stdout=f, stderr=subprocess.STDOUT).returncode
    log = open(path, errors='replace').read()
    red = {l.split()[1].split('::')[-1] for l in log.splitlines() if l.startswith('test ') and l.endswith('FAILED')}
    for block in re.findall(r'^failures:\n((?:    \S+\n)+)', log, re.M):
        red |= {l.strip().split('::')[-1] for l in block.splitlines()}
    result = re.findall(r'^test result: .*$', log, re.M)
    return code, log, red, result[-1] if result else None


def main(mut, prefix):
    for name, file, old, new, filt, test in mut:
        if file:
            n = open(os.path.join(SRC, file)).read().count(old)
            assert n == 1, (name, n)
    if sys.argv[1:] == ['pruefen']:
        print(prefix, 'alle Stellen genau einmal:', len([m for m in mut if m[1]]))
        return
    k, n = map(int, sys.argv[1].split('/'))
    os.makedirs(OUT, exist_ok=True)
    table = open(os.path.join(OUT, f'{prefix}-{k}.txt'), 'w')
    base, bad = {}, 0

    def say(*parts):
        line = ' | '.join(str(p) for p in parts)
        print('ERGEBNIS', line, flush=True)
        print(line, file=table, flush=True)

    for name, file, old, new, filt, test in mut[k - 1::n]:
        if filt not in base:
            base[filt] = cargo(f'{prefix}-{k}-grund-{len(base)}', filt)
        code, log, red, result = base[filt]
        green = code == 0 and not red and result is not None and ' 0 passed' not in result
        if test is None:
            bad += not green
            say(name, 'Grundlauf ' + filt, 'GRUEN' if green else 'NICHT GRUEN', sorted(red), result)
            continue
        ran = re.search(rf'^test (\S+::)?{re.escape(test)}\b', log, re.M) is not None
        if not (green and ran):
            bad += 1
            say(name, test, 'UNGUELTIG: Grundlauf', f'gruen={green} lief={ran}', sorted(red), result)
            continue
        path = os.path.join(SRC, file)
        text = open(path).read()
        open(path, 'w').write(text.replace(old, new))
        try:
            code, log, red, result = cargo(f'{prefix}-{name}', filt)
        finally:
            open(path, 'w').write(text)
        ok = test in red and result is not None
        bad += not ok
        word = 'ROT (wie erwartet)' if ok else ('KEIN TESTLAUF (Kompilierfehler o. ae.)' if result is None else 'GRUEN GEBLIEBEN')
        say(name, test, word, sorted(red), result)
        if not ok:
            print('\n'.join(log.splitlines()[-60:]))
    sys.exit(1 if bad else 0)
