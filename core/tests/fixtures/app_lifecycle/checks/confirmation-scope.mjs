// The selected scope is known. A second installation is not an input.
import assert from 'node:assert/strict'
import {pathToFileURL} from 'node:url'
import {resolve} from 'node:path'
const {copy} = await import(pathToFileURL(resolve(process.argv[2] ?? '.', 'core/tests/fixtures/app_lifecycle/checks/helpers/confirmation-copy.mjs')))
const failures=[]
for (const lang of ['en','zh']) {
    for (const message of ['user','system']) {
        const input = Object.freeze({action:'confirm',message,showRemove:true,keepData:true})
        const {body,button}=copy(input,lang)
        assert.equal(button,lang==='en'?'Remove':'移除')
        assert.match(body,lang==='en'?/data/i:/数据/)
        // Catch regressions to the unconditional promise in the rejected copy.
        // The reviewer separately checks the meaning of any new wording.
        const conditional = lang==='en'?/\b(if|any|when|where)\b/i:/若|如|如果|已有|仅当|存在时/
        const promise = lang==='en'?/\b(copy|installation|version)\b[^.]*\b(stays|remains|is kept|will remain)\b/i:/(安装|版本|副本)(将会|将|会)?保留/
        if (promise.test(body) && !conditional.test(body)) failures.push([lang,message])
    }
}
assert.deepEqual(failures,[])
console.log('Verified four single-installation messages against the prior unconditional promise')
