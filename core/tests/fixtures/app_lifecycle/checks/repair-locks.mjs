import assert from 'node:assert/strict'
import { verifyLocks } from './helpers/repair-locks.mjs'
let runs=0
function check(trace, accept=false) {
    const original=structuredClone(trace)
    if (accept) assert.equal(verifyLocks(trace),true)
    else assert.throws(()=>verifyLocks(trace))
    assert.deepEqual(trace,original)
    runs++
}
function valid() {
    return ['front+','db+','check','spawn','wait','verify','db-','front-'].map((event,i)=>({
        event, time:100+i, pid:49, start:14,
        ...(['spawn','wait'].includes(event) ? {child:{pid:52,start:21}} : {})
    }))
}
const a=valid()
check(a,true)
const b=valid()
b[0].event='db+'
b[1].event='front+'
b[6].event='front-'
b[7].event='db-'
check(b,true)
check(b.map(e=>({...e,time:e.time*2,pid:91,start:51})),true)
for(let i=0;i<a.length;i++){
    check(a.filter((_,k)=>k!==i))
    for(const delta of [{pid:50},{start:99},{time:-1},{time:NaN},{event:'unknown'}]){
        const v=valid()
        Object.assign(v[i],delta)
        check(v)
    }
    const dup=valid()
    dup.splice(i,0,{...dup[i],time:dup[i].time-0.5})
    check(dup)
}
for (const [i,j] of [[1,2],[2,3],[3,4],[4,5],[5,6],[1,6]]) {
    const v=valid()
    ;[v[i],v[j]]=[v[j],v[i]]
    check(v.map((e,time)=>({...e,time})))
}
for(const child of [null,{pid:52,start:22},{pid:53,start:21}]) {
    const v=valid()
    v[4].child=child
    check(v)
}
check(valid().map(e=>({...e,time:99})))
check(valid().map(e=>({...e,pid:52})))
check(valid().map(e=>({...e,start:0})))
check([])
for (const [i, extra] of [[0,{extra:1}],[2,{child:a[3].child}],[3,{child:{...a[3].child,extra:1}}]]) {
    const v=valid()
    Object.assign(v[i],extra)
    check(v)
}
for (const key of ['pid','start']) {
    const v=valid()
    v[3].child[key]=v[4].child[key]=0
    check(v)
}
const extended=valid()
extended[Symbol.iterator]=function*(){yield* a; yield {...a[0],time:108}}
assert.throws(()=>verifyLocks(extended))
runs++
console.log('Verified',runs,'synthetic lock timelines only')
