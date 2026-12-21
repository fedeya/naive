import { test } from 'node:test'
import assert from 'node:assert/strict'
import { hit, inputDecoder, layout, picture, remove } from './terminal.mjs'

test('coordinates are local to the image and respect the cell aspect ratio', () => {
  for (const [cols, rows, aspect] of [[104,40,.5], [140,50,.61], [80,25,.42]]) {
    const box = layout(cols,rows,aspect)
    assert.ok(box.left + box.width <= cols && box.top + box.height <= rows)
    assert.equal(hit(box,box.left-1,box.top),null)
    assert.equal(hit(box,box.left,box.top+box.height),null)
    const point = hit(box,box.left+box.width-1,box.top+box.height-1)
    assert.ok(point.x < box.viewport.width && point.y < box.viewport.height)
    assert.ok(point.x > .95*box.viewport.width && point.y > .95*box.viewport.height)
  }
  assert.throws(() => layout(30, 5))
})

test('a PNG is chunked as one Kitty placement with per-image deletion', () => {
  const png = Buffer.alloc(7000,17)
  const packets = [...picture(81,layout(104,40),png).matchAll(/\x1b_G([^;]*);([^\x1b]*)\x1b\\/g)]
  assert.equal(packets.length,3)
  assert.match(packets[0][1], /a=T,f=100,t=d,i=81,p=1,C=1,c=88,r=33/)
  assert.equal(packets[1][1], 'q=2,m=1')
  assert.equal(packets[2][1], 'q=2,m=0')
  assert.ok(packets.every(p=>p[2].length<=4096))
  assert.deepEqual(Buffer.from(packets.map(p=>p[2]).join(''),'base64'),png)
  assert.match(remove(81), /a=d,d=I,i=81,/)
})

test('fragmented terminal replies, SGR clicks, scroll and typed text stay separate', () => {
  const out = []
  const read = inputDecoder(ev=>out.push(ev))
  for (const c of '\x1b_Gi=55;OK\x1b\\\x1b[4;640;832t\x1b[<0;20;8M\x1b[<0;20;8m\x1b[<65;21;9MA\x1b[Aá\x1d') read(c)
  assert.deepEqual(out, [
    {type:'supported',id:55},{type:'pixels',h:640,w:832},
    {type:'mouse',code:0,col:20,row:8},{type:'mouse',code:65,col:21,row:9},
    {type:'press',key:'A'},{type:'press',key:'ArrowUp'},{type:'text',text:'á'},{type:'release'}
  ])
})
