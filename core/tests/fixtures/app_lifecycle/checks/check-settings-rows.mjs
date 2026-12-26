// Cross-repository acceptance test for the Settings visibility selector.
// Replays the seven launcher input cases through the App repository's real
// visibility.rs. It verifies neither package ownership nor uninstall authority,
// and starts no GUI.
//
//   node core/tests/fixtures/app_lifecycle/checks/check-settings-rows.mjs <yuos-app root>
//
// Needs WSL Ubuntu-24.04 with rustc on PATH or under ~/.cache/yuos-p0.
import assert from 'node:assert/strict'
import {execFileSync} from 'node:child_process'
import {copyFileSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs'
import {tmpdir} from 'node:os'
import {join, resolve} from 'node:path'
import {fileURLToPath} from 'node:url'

const DISTRO = 'Ubuntu-24.04'
const ORDERS = 100
const CASES = ['helium', 'names', 'shared', 'flatpak', 'hidden', 'nodisplay', 'unknown']
const VISIBILITY = 'products/settings/native/yuos-settings/yuos-settings/src/pages/applications/installed_apps/visibility.rs'
const FIXTURE = fileURLToPath(new URL('../list_cases.json', import.meta.url))

// Where a launcher was found decides its scope and its rank within that scope.
const LOCATIONS = [
    {dir: /^\/home\/[^/]+\/\.local\/share\/flatpak\/exports\/share\/applications$/, scope: 'FlatpakUser', rank: 0, declared: 'user'},
    {dir: /^\/var\/lib\/flatpak\/exports\/share\/applications$/, scope: 'FlatpakSystem', rank: 0, declared: 'system'},
    {dir: /^\/home\/[^/]+\/\.local\/share\/applications$/, scope: 'Desktop', rank: 0, declared: 'user'},
    {dir: /^\/usr\/local\/share\/applications$/, scope: 'Desktop', rank: 1, declared: 'system'},
    {dir: /^\/usr\/share\/applications$/, scope: 'Desktop', rank: 2, declared: 'system'},
]

// Reads whitespace-separated runs and prints the chosen indices, one line a run.
// The selection itself is entirely `visibility::visible`.
const HARNESS = `
mod visibility;
use std::io::Read;
use visibility::{Entry, Scope, visible};

fn main() {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).expect("stdin");
    let mut words = input.split_ascii_whitespace();
    while let Some(count) = words.next() {
        let count: usize = count.parse().expect("count");
        let mut field = || words.next().expect("truncated run");
        let rows: Vec<_> = (0..count)
            .map(|_| {
                let id: Vec<u8> = {
                    let hex = field();
                    (0..hex.len())
                        .step_by(2)
                        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
                        .collect()
                };
                let scope = match field() {
                    "Desktop" => Scope::Desktop,
                    "FlatpakUser" => Scope::FlatpakUser,
                    "FlatpakSystem" => Scope::FlatpakSystem,
                    other => panic!("unknown scope {other}"),
                };
                let rank: usize = field().parse().expect("rank");
                let [hidden, no_display, launchable] = [(); 3].map(|()| field() == "1");
                (String::from_utf8(id).expect("utf-8 id"), scope, rank, hidden, no_display, launchable)
            })
            .collect();
        let entries: Vec<Entry<'_>> = rows
            .iter()
            .map(|(id, scope, rank, hidden, no_display, launchable)| Entry {
                desktop_id: id,
                scope: *scope,
                rank: *rank,
                hidden: *hidden,
                no_display: *no_display,
                launchable: *launchable,
            })
            .collect();
        let chosen: Vec<String> = visible(&entries).iter().map(usize::to_string).collect();
        println!("={}", chosen.join(","));
    }
}
`

// Constant script; the build directory arrives as $1 and is never interpolated.
const BUILD_AND_RUN = [
    'set -eu',
    'cache="$HOME/.cache/yuos-p0"',
    'if [ -x "$cache/cargo/bin/rustc" ]; then export CARGO_HOME="$cache/cargo" RUSTUP_HOME="$cache/rustup" PATH="$cache/cargo/bin:$PATH"; fi',
    'cd -- "$1"',
    'rustc --edition 2024 -o harness main.rs >&2',
    'exec ./harness',
].join('\n')

function loadCases() {
    const {schema, cases} = JSON.parse(readFileSync(FIXTURE, 'utf8'))
    assert.equal(schema, 1, 'fixture schema')
    assert.deepEqual(cases.map(c => c.id).sort(), [...CASES].sort(), 'missing, extra or repeated case')
    const keys = new Set()
    return cases.map(({id, entries, rows}) => {
        assert.ok(Array.isArray(entries) && entries.length > 0, `${id}: no entries`)
        assert.ok(Array.isArray(rows), `${id}: no rows`)
        for (const {key} of entries) {
            assert.ok(typeof key === 'string' && key, `${id}: entry without a key`)
            assert.ok(!keys.has(key), `${id}: duplicate key ${key}`)
            keys.add(key)
        }
        const own = new Set(entries.map(e => e.key))
        assert.equal(new Set(rows).size, rows.length, `${id}: duplicate key in rows`)
        for (const key of rows) assert.ok(own.has(key), `${id}: rows names unknown key ${key}`)
        return {id, rows: [...rows].sort(), entries: entries.map(e => input(id, e))}
    })
}

// Test data only becomes the selector's input; `exec` is never run.
function input(id, entry) {
    const {key, desktopId, path, scope, exec, hidden = false, noDisplay = false} = entry
    const slash = path.lastIndexOf('/')
    assert.equal(path.slice(slash + 1), desktopId, `${id}/${key}: desktopId differs from file name`)
    const location = LOCATIONS.find(l => l.dir.test(path.slice(0, slash)))
    assert.ok(location, `${id}/${key}: unrecognised launcher directory ${path}`)
    assert.equal(scope, location.declared, `${id}/${key}: scope disagrees with path`)
    assert.equal(typeof hidden, 'boolean', `${id}/${key}: hidden`)
    assert.equal(typeof noDisplay, 'boolean', `${id}/${key}: noDisplay`)
    const launchable = typeof exec === 'string' && exec.trim() !== ''
    const flag = value => value ? 1 : 0
    return {
        key,
        line: [Buffer.from(desktopId, 'utf8').toString('hex'), location.scope, location.rank,
            flag(hidden), flag(noDisplay), flag(launchable)].join(' '),
    }
}

// The n-th permutation, wrapping at length!, so small cases cover every order.
function permutation(items, n) {
    const pool = [...items]
    const out = []
    while (pool.length > 0) {
        const at = n % pool.length
        n = Math.floor(n / pool.length)
        out.push(...pool.splice(at, 1))
    }
    return out
}

function run(appRoot, runs) {
    const work = mkdtempSync(join(tmpdir(), 'yuos-settings-rows-'))
    try {
        copyFileSync(join(appRoot, VISIBILITY), join(work, 'visibility.rs'))
        writeFileSync(join(work, 'main.rs'), HARNESS)
        const wsl = (args, options) => execFileSync('wsl.exe', ['-d', DISTRO, '--exec', ...args],
            {encoding: 'utf8', stdio: ['pipe', 'pipe', 'pipe'], timeout: 300_000, ...options})
        const linux = wsl(['wslpath', '-a', '-u', work]).replace(/\r?\n$/, '')
        const stdin = runs.map(r => `${r.order.length} ${r.order.map(e => e.line).join(' ')}`).join('\n')
        return wsl(['bash', '-c', BUILD_AND_RUN, 'bash', linux], {input: stdin})
    } finally {
        rmSync(work, {recursive: true, force: true})
    }
}

function main(args) {
    assert.equal(args.length, 1, 'usage: check-settings-rows.mjs <yuos-app root>')
    const cases = loadCases()
    const runs = cases.flatMap(c => Array.from({length: ORDERS},
        (_, n) => ({case: c, n, order: permutation(c.entries, n)})))
    const lines = run(resolve(args[0]), runs).split('\n').filter(line => line !== '')
    assert.equal(lines.length, runs.length, `selector answered ${lines.length} of ${runs.length} runs`)

    let checked = 0
    for (const [at, {case: c, n, order}] of runs.entries()) {
        const where = `${c.id}, order ${n} [${order.map(e => e.key).join(', ')}]`
        assert.match(lines[at], /^=(\d+(,\d+)*)?$/, `${where}: malformed answer`)
        const indices = lines[at].length > 1 ? lines[at].slice(1).split(',').map(Number) : []
        const chosen = indices.map(i => {
            assert.ok(i < order.length, `${where}: index ${i} out of range`)
            return order[i].key
        })
        assert.equal(new Set(chosen).size, chosen.length, `${where}: duplicate key chosen`)
        assert.deepEqual(chosen.sort(), c.rows, `${where}: chosen rows differ from fixture`)
        checked++
    }
    assert.equal(checked, CASES.length * ORDERS, 'run count')
    console.log(`PASS: ${cases.length} cases, ${checked} runs through the App's visibility.rs`)
}

try {
    main(process.argv.slice(2))
} catch (error) {
    console.error(`FAIL C.2: ${error.message}`)
    if (error.stderr) console.error(String(error.stderr).trim())
    process.exitCode = 1
}
