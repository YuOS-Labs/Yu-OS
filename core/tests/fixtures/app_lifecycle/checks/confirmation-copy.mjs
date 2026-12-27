import assert from 'node:assert/strict'
import { copy } from './helpers/confirmation-copy.mjs'
let count=0
for(const lang of ['en','zh']){
    const texts=new Set()
    for(const [action,keys] of [['blocked',['unknown','offline','dependency']],['refresh',['changed']],['confirm',['remove','shared','user','system']]]){
        for(const message of keys){
            const item={action,message,showRemove:action==='confirm',keepData:true}
            const expected=copy(item,lang)
            const polluted={...item,path:'/private/secret',package:'secret',reason:'secret'}
            assert.deepEqual(copy(polluted,lang),expected)
            assert.deepEqual(Object.keys(expected).sort(),['body','button'])
            assert.equal(typeof expected.body,'string')
            assert.ok(expected.body.trim().length>8 && !/secret|PROTECTED_|<|>/.test(expected.body))
            assert.equal(/[\u4e00-\u9fa5]/.test(expected.body),lang==='zh')
            assert.equal(expected.button,action==='blocked'?null:lang==='zh'?(action==='refresh'?'刷新':'移除'):(action==='refresh'?'Refresh':'Remove'))
            texts.add(expected.body)
            for(const bad of [{...item,showRemove:!item.showRemove},{...item,keepData:false},{...item,action:'other'},{...item,message:'secret'},null,{}])
                assert.deepEqual(copy(bad,lang),copy({action:'blocked',message:'unknown',showRemove:false,keepData:true},lang))
            count++
        }
    }
    assert.equal(texts.size,8)
}
console.log('Verified',count,'localized offline decisions and malformed input fallback')
