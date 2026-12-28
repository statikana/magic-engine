#!/usr/bin/env python3
"""Reads what XMage's tests set up, do and expect, as data: one JSON object a line.

  python3 -I tools/xmage/read_tests.py mage/Mage.Tests/src/test/java > scenarios.jsonl

Only facts are taken: which cards are where, who does what in which step, and what has to be true
afterwards. A test is left out when something in it isn't understood; stderr says how often and why.
XMage (https://github.com/magefree/mage) is under the MIT license. See docs/xmage.md.
"""
import collections
import json
import pathlib
import re
import sys

STEPS = {
    'UNTAP': 'untap', 'UPKEEP': 'upkeep', 'DRAW': 'draw', 'PRECOMBAT_MAIN': 'main1',
    'BEGIN_COMBAT': 'begin_combat', 'DECLARE_ATTACKERS': 'declare_attackers',
    'DECLARE_BLOCKERS': 'declare_blockers', 'FIRST_COMBAT_DAMAGE': 'first_strike_damage',
    'COMBAT_DAMAGE': 'combat_damage', 'END_COMBAT': 'end_combat', 'POSTCOMBAT_MAIN': 'main2',
    'END_TURN': 'end_step', 'CLEANUP': 'cleanup',
}
ZONES = {'BATTLEFIELD', 'HAND', 'LIBRARY', 'GRAVEYARD', 'EXILED', 'COMMAND'}
# Says nothing about the game, or only how the test is run.
NOTHING = re.compile(
    r'^(setStrictChooseMode|skipInitShuffling|show\w+|logger\.|LOGGER\.|System\.out|assertAllCommandsUsed'
    r'|assertChoicesCount|assertTargetsCount|assertActions\w+|super\.setUp|disableManaAutoPayment$)'
)
BASES = {'CardTestPlayerBase': 2, 'CardTestPlayerBaseWithAIHelps': 2}


class Unread(Exception):
    pass


def without_comments(t):
    out, i, n = [], 0, len(t)
    while i < n:
        c = t[i]
        if c == '"':
            j = i + 1
            while t[j] != '"':
                j += 2 if t[j] == '\\' else 1
            out.append(t[i:j + 1])
            i = j + 1
        elif t.startswith('//', i):
            i = t.find('\n', i) if t.find('\n', i) >= 0 else n
        elif t.startswith('/*', i):
            i = t.index('*/', i) + 2
        elif c == "'":
            j = i + 1
            while t[j] != "'":
                j += 2 if t[j] == '\\' else 1
            out.append(t[i:j + 1])
            i = j + 1
        else:
            out.append(c)
            i += 1
    return ''.join(out)


def split(t, by):
    """At `by`, but not inside brackets or quotes."""
    out, depth, start, i = [], 0, 0, 0
    while i < len(t):
        c = t[i]
        if c == '"':
            i += 1
            while t[i] != '"':
                i += 2 if t[i] == '\\' else 1
        elif c in '([{':
            depth += 1
        elif c in ')]}':
            depth -= 1
        elif c == by and depth == 0:
            out.append(t[start:i])
            start = i + 1
        i += 1
    out.append(t[start:])
    return [x.strip() for x in out if x.strip()]


def block(t, at):
    """What's between the brace at `at` and its partner."""
    depth, i = 0, at
    while True:
        c = t[i]
        if c == '"':
            i += 1
            while t[i] != '"':
                i += 2 if t[i] == '\\' else 1
        elif c == '{':
            depth += 1
        elif c == '}':
            depth -= 1
            if depth == 0:
                return t[at + 1:i]
        i += 1


class Named(str):
    """An enum's constant or a class, not a text: CounterType.P1P1."""
    def __new__(cls, kind, name):
        s = super().__new__(cls, name)
        s.kind = kind
        return s


def value(e, env):
    e = e.strip()
    if e in env:
        return env[e]
    if m := re.fullmatch(r'EmptyNames\.(\w+)\.getTestCommand\(\)', e):
        return '[nameless]'
    if e in ('CHOICE_SKIP', 'TARGET_SKIP', 'MODE_SKIP', 'NO_TARGET'):
        return Named('TestPlayer', e)
    parts = split(e, '+')
    if len(parts) > 1 and any('"' in p or isinstance(env.get(p), str) for p in parts):
        return ''.join(str(value(p, env)) for p in parts)
    if re.fullmatch(r'"(?:[^"\\]|\\.)*"', e):
        return json.loads(e) if '\\' in e and "\\'" not in e else e[1:-1].replace("\\'", "'").replace('\\"', '"')
    if re.fullmatch(r'-?\d+', e):
        return int(e)
    # "20 - 3", "2 * times"
    sum_ = re.sub(r'\b[a-zA-Z_]\w*\b', lambda m: str(env[m[0]]) if type(env.get(m[0])) is int else m[0], e)
    if re.fullmatch(r'[\d\s()*/+-]+', sum_) and re.search(r'\d', sum_):
        try:
            return int(eval(sum_.replace('/', '//'), {'__builtins__': {}}))
        except SyntaxError:
            raise Unread('a sum') from None
    if e in ('true', 'false'):
        return e == 'true'
    if m := re.fullmatch(r'(?:this\.)?player([A-D])(?:\.getName\(\)|\.getId\(\))?', e):
        return Named('player', m[1])
    if m := re.fullmatch(r'(?:mage\.constants\.|Constants\.)?(Zone|PhaseStep|CounterType|SubType|CardType|StackClause|ManaType|TestPlayer|SuperType|ComparisonScope|EmptyNames)\.([A-Z]\w*)((?:\.\w+\(\w*\))*)', e):
        if m[1] == 'EmptyNames' or m[3] not in ('', '.getName()', '.createInstance()', '.toString()', '.getTestCommand()'):
            raise Unread('value ' + m[1] + m[3])
        return Named(m[1], m[2])
    if m := re.fullmatch(r'Filter\.ComparisonScope\.(\w+)', e):
        return Named('Scope', m[1])
    if m := re.fullmatch(r'(?:new\s+)?(\w+)Ability(?:\.class|\.getInstance\(\)|\((.*)\))', e, re.S):
        return Named('ability', m[1] + (' ' + m[2] if m[2] else ''))
    raise Unread('value ' + re.sub(r'"[^"]*"', '"…"', e)[:40])


def is_player(v):
    return isinstance(v, Named) and v.kind == 'player'


def name(v):
    """A card's name, without the alias it's given."""
    if not isinstance(v, str) or isinstance(v, Named):
        raise Unread('a name that is no text')
    return v


class Scenario:
    def __init__(self):
        self.setup, self.do, self.stages, self.expect = [], [], [], None
        self.hints = collections.defaultdict(lambda: {'choices': [], 'targets': [], 'modes': []})
        self.life, self.cleared, self.aliases, self.left_out = {}, [], {}, []
        self.stop, self.on_top = None, False

    def plain(self, s):
        """With each alias back to the card it stands for: "@lion.2"."""
        def back(m):
            return self.aliases.get(m[1], m[0])
        return re.sub(r'@([A-Za-z_]\w*)(?:\.\d+)?', back, s)

    def act(self, who, turn, step, what, **more):
        if not is_player(who):
            raise Unread('who')
        self.do.append({'who': str(who), 'turn': turn, 'step': STEPS[step], 'do': what, **more})

    def add(self, a):
        zone, who, card = a[0], a[1], name(a[2])
        if zone not in ZONES:
            raise Unread('zone ' + zone)
        if '@' in card:
            card, alias = card.split('@', 1)
            self.aliases[alias.split('.')[0]] = card
        n, tapped = (a[3] if len(a) > 3 else 1), (a[4] if len(a) > 4 else False)
        zone = {'EXILED': 'exile'}.get(zone, zone.lower())
        self.setup.append({'who': str(who), 'zone': zone, 'card': card, 'n': n, 'tapped': tapped})

    def targets(self, t):
        if is_player(t):
            return ['Player' + t]
        if isinstance(t, Named):
            return [] if t == 'NO_TARGET' else [str(t)]
        return [self.plain(x) for x in t.split('^')]

    def call(self, f, a):
        if f == 'addCard':
            return self.add(a)
        if f == 'setLife':
            self.life[str(a[0])] = a[1]
            return None
        if f in ('removeAllCardsFromLibrary', 'removeAllCardsFromHand'):
            self.cleared.append(str(a[0]) + (' library' if 'Library' in f else ' hand'))
            return None
        if f == 'setStopAt':
            self.stop = (a[0], STEPS[a[1]])
            return None
        if f == 'execute':
            if self.stop is None:
                self.stop = (2, 'untap')
            self.expect = []
            self.stages.append({'turn': self.stop[0], 'step': self.stop[1], 'expect': self.expect})
            return None
        if f == 'setChoice':
            c = a[1]
            c = ('Yes' if c else 'No') if isinstance(c, bool) else self.plain(str(c)) if not isinstance(c, Named) else '[' + c + ']'
            self.hints[str(a[0])]['choices'] += [c] * (a[2] if len(a) > 2 else 1)
            return None
        if f == 'setChoiceAmount':
            self.hints[str(a[0])]['choices'] += [f'X={n}' for n in a[1:]]
            return None
        if f == 'setModeChoice':
            self.hints[str(a[0])]['modes'].append('[' + a[1] + ']' if isinstance(a[1], Named) else str(a[1]))
            return None
        if f == 'addTarget':
            t = 'Player' + a[1] if is_player(a[1]) else '[' + a[1] + ']' if isinstance(a[1], Named) else self.plain(a[1])
            self.hints[str(a[0])]['targets'] += [t] * (a[2] if len(a) > 2 else 1)
            return None
        if f == 'addTargetAmount':
            t = 'Player' + a[1] if is_player(a[1]) else self.plain(str(a[1]))
            self.hints[str(a[0])]['targets'].append(t + (f'^X={a[2]}' if len(a) > 2 else ''))
            return None
        if f == 'castSpell':
            return self.cast(a)
        if f == 'activateAbility':
            return self.use(a)
        if f == 'activateManaAbility':
            for _ in range(a[4] if len(a) > 4 else 1):
                self.act(a[2], a[0], a[1], 'mana', text=self.plain(a[3]))
            return None
        if f == 'playLand':
            return self.act(a[2], a[0], a[1], 'land', card=self.plain(name(a[3])))
        if f == 'waitStackResolved':
            whom = [a[2]] if len(a) > 2 and is_player(a[2]) else [Named('player', p) for p in 'AB']
            some = type(a[-1]) is int and len(a) > 2 and a[-1]
            one = bool(some) or a[-1] is True
            for w in whom:
                for _ in range(some or 1):
                    self.act(w, a[0], a[1], 'wait', one=one)
            return None
        if f == 'attack':
            whom = None
            if len(a) > 3:
                whom = 'Player' + a[3] if is_player(a[3]) else self.plain(a[3])
            if isinstance(a[2], Named):
                return None if a[2] == 'ATTACK_SKIP' else self.fail('attack')
            if a[2] == '[nameless]':
                raise Unread('attack with something nameless')
            return self.act(a[1], a[0], 'DECLARE_ATTACKERS', 'attack', card=self.plain(a[2]), whom=whom)
        if f == 'attackSkip' or f == 'blockSkip':
            return None
        if f == 'block':
            return self.act(a[1], a[0], 'DECLARE_BLOCKERS', 'block', card=self.plain(a[2]), whom=self.plain(a[3]))
        if f == 'addCounters':
            return self.act(a[2], a[0], a[1], 'counters', card=self.plain(a[3]), counter=str(a[4]), n=a[5])
        if f == 'concede':
            return self.act(a[2], a[0], a[1], 'concede')
        if f.startswith('check'):
            e = self.check(f, a[3], a[4:])
            if e is None:
                self.left_out.append(f)
            else:
                self.act(a[3], a[1], a[2], 'check', expect=e)
            return None
        if f.startswith('assert'):
            e = self.expected(f, a)
            if e is None:
                self.left_out.append(f)
            elif self.expect is None:
                raise Unread('expects something before it runs')
            else:
                self.expect.append(e)
            return None
        raise Unread(f)

    def fail(self, why):
        raise Unread(why)

    def on_stack(self, a):
        """"Only while this is (not) on the stack"."""
        spell, clause = self.plain(name(a[0])), a[1] if len(a) > 1 else None
        if len(a) > 2 or (clause is not None and not isinstance(clause, Named)):
            raise Unread('on top of the stack')
        return {'spell': spell, 'there': clause in (None, 'WHILE_ON_STACK')}

    def cast(self, a):
        turn, step, who, card, more = a[0], a[1], a[2], self.plain(name(a[3])), a[4:]
        targets, wait, stack = [], False, None
        if more and isinstance(more[0], bool):
            wait = more[0]
        elif more:
            targets = self.targets(more[0])
            if len(more) > 1:
                if isinstance(more[1], bool):
                    wait = more[1]
                elif isinstance(more[1], int):
                    raise Unread('mana in the pool')
                else:
                    stack = self.on_stack(more[1:])
        self.act(who, turn, step, 'cast', card=card, targets=targets, stack=stack)
        if wait:
            self.act(who, turn, step, 'wait', one=False)

    def use(self, a):
        turn, step, who, text, more = a[0], a[1], a[2], self.plain(name(a[3])), a[4:]
        targets, stack = [], None
        if len(more) == 1:
            targets = self.targets(more[0])
        elif len(more) in (2, 3) and (len(more) == 2 or isinstance(more[2], Named)):
            targets, stack = self.targets(more[0]), self.on_stack(more[1:])
        else:
            targets = [x for t in more for x in self.targets(t)]
        self.act(who, turn, step, 'use', text=text, targets=targets, stack=stack)

    def check(self, f, who, a):
        kind = f[5:]
        if kind == 'PT':
            return self.expected('assertPowerToughness', [who] + a)
        if kind == 'Life':
            return self.expected('assertLife', [who] + a)
        if kind == 'PermanentCount':
            return self.expected('assertPermanentCount', a if is_player(a[0]) else [who] + a)
        if kind == 'PermanentTapped':
            a = a if is_player(a[0]) else [who] + a
            return {'is': 'tapped', 'who': str(a[0]), 'card': self.plain(a[1]), 'tapped': a[2], 'n': a[3]}
        if kind == 'PermanentCounters':
            return self.expected('assertCounterCount', [who] + a)
        if kind == 'HandCardCount':
            return self.expected('assertHandCount', [who] + a)
        if kind in ('HandCount', 'GraveyardCount', 'LibraryCount', 'ExileCount'):
            return self.expected('assert' + kind, [who] + a)
        if kind == 'Ability':
            return self.expected('assertAbility', [who] + a)
        if kind == 'StackSize':
            return {'is': 'stack', 'n': a[0]}
        if kind == 'PlayableAbility':
            return {'is': 'playable', 'who': str(who), 'text': self.plain(a[0]), 'has': a[1]}
        return None

    def expected(self, f, a):
        kind = f[6:]
        c = lambda v: self.plain(name(v))
        if kind == 'Life':
            return {'is': 'life', 'who': str(a[0]), 'n': a[1]}
        if kind in ('PermanentCount', 'GraveyardCount', 'HandCount', 'LibraryCount', 'TokenCount', 'ExileCount', 'CommandZoneCount'):
            zone = {'Permanent': 'battlefield', 'Token': 'battlefield', 'CommandZone': 'command'}.get(kind[:-5], kind[:-5].lower())
            who = str(a[0]) if is_player(a[0]) else None
            rest = a[1:] if who else a
            e = {'is': 'count', 'zone': zone, 'who': who, 'n': rest[-1]}
            if len(rest) > 1:
                e['card'] = c(rest[0])
            if not isinstance(e['n'], int) or len(rest) > 2:
                raise Unread(f)
            if kind == 'TokenCount':
                e['token'] = True
            return e
        if kind in ('PowerToughness', 'BasePowerToughness'):
            if kind.startswith('Base') or len(a) > 5:
                return None
            every = len(a) > 4 and a[4] == 'All'
            return {'is': 'size', 'who': str(a[0]), 'card': c(a[1]), 'size': [a[2], a[3]], 'every': every}
        if kind == 'CounterCount':
            who = str(a[0]) if is_player(a[0]) else None
            rest = a[1:] if who else a
            if len(rest) == 2 and isinstance(rest[0], Named):
                return {'is': 'playerCounters', 'who': who, 'counter': str(rest[0]), 'n': rest[1]}
            return {'is': 'counters', 'who': who, 'card': c(rest[0]), 'counter': str(rest[1]), 'n': rest[2]}
        if kind == 'Tapped':
            return {'is': 'tapped', 'who': None, 'card': c(a[0]), 'tapped': a[1], 'n': None}
        if kind == 'TappedCount':
            return {'is': 'tapped', 'who': None, 'card': c(a[0]), 'tapped': a[1], 'n': a[2]}
        if kind == 'Ability':
            if not isinstance(a[2], Named) or a[2].kind != 'ability':
                return None
            return {'is': 'keyword', 'who': str(a[0]), 'card': c(a[1]), 'keyword': str(a[2]), 'has': a[3], 'n': a[4] if len(a) > 4 else None}
        if kind in ('Type', 'NotType', 'Subtype', 'NotSubtype'):
            has = not kind.startswith('Not') and (a[2] is not False if len(a) > 2 else True)
            if len(a) > 2 and not isinstance(a[2], bool):
                return None
            return {'is': 'type', 'card': c(a[0]), 'type': str(a[1]), 'has': has}
        if kind == 'Color' and isinstance(a[2], str) and not isinstance(a[2], Named):
            return {'is': 'color', 'who': str(a[0]), 'card': c(a[1]), 'colors': a[2], 'has': a[3]}
        if kind == 'AttachedTo':
            return {'is': 'attached', 'who': str(a[0]), 'card': c(a[1]), 'to': c(a[2]), 'has': a[3]}
        if kind == 'DamageReceived':
            return {'is': 'damage', 'who': str(a[0]), 'card': c(a[1]), 'n': a[2]}
        if kind in ('WonTheGame', 'LostTheGame', 'HasNotWonTheGame', 'HasNotLostTheGame'):
            return {'is': 'over', 'who': str(a[0]), 'won': 'Won' in kind, 'has': 'Not' not in kind}
        return None


def constants(t, env):
    """`String lion = "Silvercoat Lion";`, of the class."""
    for s in split(t, ';'):
        m = re.search(r'\b(?:String|int|boolean|Integer)\s+(\w+)\s*=\s*(.+)$', s, re.S)
        try:
            if m:
                env[m[1]] = value(m[2], env)
        except (Unread, ValueError):
            pass
    return env


def run(body, env, methods, sc, depth=0):
    for s in split(body, ';'):
        s = s.strip()
        if NOTHING.match(s):
            continue
        if m := re.fullmatch(r'(?:final\s+)?(?:String|int|boolean|Integer)\s+(\w+)\s*=\s*(.+)', s, re.S):
            env[m[1]] = value(m[2], env)
            continue
        m = re.fullmatch(r'(?:this\.|super\.)?(\w+)\s*\((.*)\)', s, re.S)
        if not m:
            raise Unread('statement ' + re.sub(r'\s+', ' ', re.sub(r'"[^"]*"', '"…"', s))[:32])
        f, args = m[1], split(m[2], ',')
        if f in methods and depth < 4:
            params, inner = methods[f]
            if len(params) != len(args):
                raise Unread('another method of the same name')
            run(inner, {**env, **{p: value(x, env) for p, x in zip(params, args)}}, methods, sc, depth + 1)
            continue
        sc.call(f, [value(x, env) for x in args])


def tests(path):
    t = without_comments(path.read_text(errors='replace'))
    c = re.search(r'\bclass\s+(\w+)(?:\s+extends\s+(\w+))?', t)
    if not c or '@Test' not in t:
        return
    body = block(t, t.index('{', c.end()))
    methods, found = {}, []
    # Everything at the top level of the class: fields and methods.
    outside, i = [], 0
    for m in re.finditer(r'((?:@\w+(?:\([^)]*\))?\s*)*)((?:(?:public|private|protected|static|final|abstract)\s+)*)([\w<>\[\], ]+?)\s+(\w+)\s*\(([^)]*)\)\s*(?:throws[\w\s,.]+)?\{', body):
        if m.start() < i:
            continue
        inner = block(body, m.end() - 1)
        outside.append(body[i:m.start()])
        i = m.end() + len(inner) + 1
        params = [p.split()[-1] for p in split(m[5], ',')]
        if '@Test' in m[1]:
            found.append((m[4], m[1], inner))
        else:
            methods[m[4]] = (params, inner)
    outside.append(body[i:])
    fields = constants(' '.join(outside), {})
    for test, marks, inner in found:
        yield c[1], c[2], test, marks, inner, fields, methods


def main():
    root = pathlib.Path(sys.argv[1])
    why, read = collections.Counter(), 0
    for path in sorted(root.rglob('*.java')):
        for cls, base, test, marks, inner, fields, methods in tests(path):
            name_ = str(path.relative_to(root).with_suffix('')).removeprefix('org/mage/test/') + '#' + test
            try:
                if '@Ignore' in marks or 'expected' in marks:
                    raise Unread('ignored there, or has to fail')
                if base not in BASES:
                    raise Unread('base ' + str(base))
                if 'createNewGameAndPlayers' in methods or cls in methods:
                    raise Unread('its own kind of game')
                sc = Scenario()
                run(inner, dict(fields), methods, sc)
                if not any(s['expect'] for s in sc.stages) and not any(d['do'] == 'check' for d in sc.do):
                    raise Unread('nothing expected that is known: ' + ', '.join(sorted(set(sc.left_out)))[:40])
            except Unread as e:
                why[str(e)] += 1
                continue
            except (IndexError, KeyError, ValueError, TypeError) as e:
                why['BUG ' + type(e).__name__ + ' ' + str(e)[:40]] += 1
                continue
            read += 1
            print(json.dumps({
                'id': name_, 'players': BASES[base], 'setup': sc.setup, 'life': sc.life, 'cleared': sc.cleared,
                'do': sc.do, 'hints': sc.hints, 'stages': sc.stages, 'leftOut': sorted(set(sc.left_out)),
            }, ensure_ascii=False))
    print(f'{read} tests read, {sum(why.values())} not', file=sys.stderr)
    for w, n in why.most_common(60):
        print(f'  {n:5} {w}', file=sys.stderr)


main()
