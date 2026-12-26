// Read only the pinned test input, never a package database or user launcher.
import assert from 'node:assert/strict'
import {readFileSync} from 'node:fs'
const root='core/tests/fixtures/app_lifecycle/'
const data=JSON.parse(readFileSync(root+'p0_baseline.json','utf8'))
const notes=readFileSync(root+'README.md','utf8')
assert.equal(data.schema,1)
for (const key of ['5be9c5ee3','5e607d5d3','c7e048d2','1e724fed','4768c8f','Yu-OS/issues/84','yuos-app/issues/5']) assert.ok(notes.includes(key),key)
assert.equal(data.versions['yuos-desktop'],'1:0.1.0+r20261225.02')
assert.equal(data.versions['helium-bin'],'0.23.4.1-1')
const entries=[
  ['/usr/local/share/applications/helium.desktop','yuos-desktop','/usr/local/bin/yuos-open-browser %U'],
  ['/usr/share/applications/helium.desktop','helium-bin','helium %U']
]
assert.deepEqual(data.launchers.map(x=>[x.path,x.owner,x.exec]),entries)
const specs=[
  ['desktop-direct','yuos-desktop',['yuos-desktop'],true],
  ['desktop-indirect','helium-bin',['helium-bin','yuos-app-browser','yuos-apps-agent','yuos-desktop'],true],
  ['independent','fixture-editor',['fixture-editor'],false],
  ['headless','helium-bin',['helium-bin'],false],
]
assert.equal(data.cases.length,specs.length)
for(const [id,target,actions,blocked] of specs) {
  const c=data.cases.find(x=>x.id===id)
  assert.ok(c,id)
  assert.equal(c.kind,id.startsWith('desktop-')?'reported-simulation':'synthetic',id)
  assert.equal(c.target,target,id)
  assert.equal(c.expectedProtected,blocked,id)
  assert.deepEqual([...c.remove].sort(),[...actions].sort(),id)
  assert.deepEqual(c.aptLines.map(line=>{
    assert.match(line,/^Remv [a-z0-9][a-z0-9+.-]*(?: \[[^\]\r\n]+\])?$/)
    return line.split(' ')[1]
  }).sort(),[...actions].sort(),id)
  for(const name of c.remove) assert.ok(c.installed.includes(name),id+' missing '+name)
  assert.equal(c.installed.includes('yuos-desktop'),id!=='headless')
  if(id==='headless') assert.deepEqual([...c.installed].sort(),['helium-bin','yuos-core'])
  console.log(id, target, '=>', actions.join(', '))
}
console.log('PASS: 2 launchers, 2 reported plans, 2 synthetic controls. No live solver or uninstall.')
