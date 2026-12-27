// Synthetic observations only. These are not measurements of dpkg or a VM.
import assert from 'node:assert/strict'
import {checkBoundary} from './helpers/repair-boundaries.mjs'

const pkg = (name, state, version = '1.0') => ({name, arch: 'amd64', version, state})
const target = pkg('fixture-alpha', 'half-configured')
const other = pkg('fixture-other', 'installed')
const done = {...target, state: 'installed'}
const unstarted = {
    before: [target], after: null, locks: {frontend: true, database: true},
    starts: 0, args: [], autoReplay: false, changedOutside: [], exitCode: null,
}
// before/after are full inventories. changedOutside lists changed non-target
// identities as name:arch. Order is irrelevant. No dispatch means after=null.
// REPAIR_REQUIRED is a preview refusal, no lock timing policy is implied.
// LOCK_BUSY only records that execution hasn't started with a lock missing.
const samples = [
    {...unstarted, before: [pkg('fixture-alpha','triggers-awaited')], result:'REPAIR_REQUIRED'},
    {...unstarted, before: [pkg('fixture-alpha','half-installed'),pkg('fixture-beta','unpacked')], result:'REPAIR_REQUIRED'},
    {...unstarted, locks:{frontend:false,database:false}, result:'LOCK_BUSY'},
    {...unstarted, locks:{frontend:true,database:false}, result:'LOCK_BUSY'},
    {...unstarted, before:[target,other], after:[{...other,version:'1.1'},done],
        result:'indeterminate', starts:1, args:['--configure','fixture-alpha:amd64'],
        exitCode:0, changedOutside:['fixture-other:amd64']},
]
let passed = 0
function accept(observation) {
    const input = structuredClone(observation)
    assert.equal(checkBoundary(input), true)
    assert.deepEqual(input, observation)
    passed++
}
function reject(observation) {
    assert.throws(() => checkBoundary(structuredClone(observation)))
    passed++
}
for (const s of samples) {
    accept(s)
    for (const key of Object.keys(s)) {
        const input = structuredClone(s)
        delete input[key]
        reject(input)
    }
    reject({...s, starts:s.starts+1})
    reject({...s, autoReplay:true})
    reject({...s, args:['--configure','-a']})
    reject({...s, result:'applied'})
    reject({...s, before:[...s.before,s.before[0]]})
}
const [awaited,half,busy,,trigger] = samples
accept({...half,before:[half.before[0]]})
reject({...awaited,before:[target]})
reject({...busy,locks:unstarted.locks})
reject({...trigger,locks:busy.locks})
reject({...trigger,changedOutside:[]})
reject({...trigger,changedOutside:['fixture-alpha:amd64']})
reject({...trigger,after:[done,other]})
reject({...trigger,after:[done,done]})
reject({...trigger,exitCode:null})
accept({...trigger,after:[done]})
accept({...trigger,after:[done,{...other,state:'config-files'}]})
const extra = pkg('fixture-extra','installed')
accept({...trigger,after:[done,other,extra],changedOutside:['fixture-extra:amd64']})
accept({...trigger,before:[extra,target,other],after:[done],changedOutside:['fixture-other:amd64','fixture-extra:amd64']})
console.log('Verified '+passed+' synthetic repair boundary checks')
