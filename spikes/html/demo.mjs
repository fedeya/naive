import { once } from 'node:events'
import { randomInt } from 'node:crypto'
import { readFile } from 'node:fs/promises'
import { basename, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { stdin, stdout } from 'node:process'
import { at, hit, inputDecoder, layout, picture, probe, remove } from './terminal.mjs'
import { viewHTML } from './viewer.mjs'

const example = fileURLToPath(new URL('../../docs/mockup.html', import.meta.url))
const file = process.argv[2] ? resolve(process.argv[2]) : example
const name = basename(file).replace(/[^a-zA-Z0-9._ -]/g, '_')
const id = randomInt(1, 0x7fffffff)
const enter = '\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h'
const leave = '\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l'
const line = (row, text, color = 252) =>
  at(row) + '\x1b[2K\x1b[38;5;' + color + 'm' + text.slice(0, stdout.columns - 1) + '\x1b[0m'

async function main() {
  if (!stdin.isTTY || !stdout.isTTY) throw Error('Run the demo in an interactive terminal.')
  const html = await readFile(file, 'utf8')
  const done = Promise.withResolvers()
  const ready = Promise.withResolvers()
  let box, viewer, lastFrame, poll, expired, scheduled, busy = false
  let active = false, stopped = false, aspect = 0.5
  const events = []
  function stop(error) {
    if (stopped) return
    stopped = true
    ready.resolve(false)
    done.resolve(error)
  }
  function footer() {
    stdout.write(line(stdout.rows, active
      ? '  WEB     keyboard and mouse control HTML   Ctrl+] back   Ctrl+C quit'
      : '  NORMAL  Enter or click to use the prototype   q quit', active ? 183 : 122))
  }
  function chrome() {
    box = layout(stdout.columns, stdout.rows, aspect)
    stdout.write('\x1b[2J' + line(1,'  naive   /   artifacts                                   local demo',122)
      + line(2, file === example ? '  fede    Show me an interactive prototype of Naive.' : '  fede    Open this HTML in the conversation.')
      + line(4,'  codex   ' + name + '   ·   Interactive HTML',183))
    footer()
    lastFrame = null
  }

  // One render at a time. Coalesce key bursts and avoid retransmitting idle frames.
  async function flush() {
    if (busy || stopped || !viewer) return
    busy = true
    try {
      while (events.length && !stopped) {
        const ev = events.shift()
        if (ev.type === 'resize') {
          stdout.write(remove(id))
          chrome()
          await viewer.resize(box.viewport)
        } else await viewer.handle(ev)
      }
      if (stopped) return
      const png = await viewer.capture()
      if (!stopped && !png.equals(lastFrame ?? Buffer.alloc(0))) {
        lastFrame = png
        if (!stdout.write(picture(id, box, png))) await once(stdout,'drain')
      }
    } catch (error) {
      stop(error)
    } finally {
      busy = false
      if (events.length && !stopped) schedule()
    }
  }
  function schedule(event) {
    if (event) events.push(event)
    if (!scheduled) scheduled = setImmediate(() => { scheduled = null; flush() })
  }
  function resize() {
    stdout.write('\x1b[14t')
    if (viewer) schedule({type:'resize'})
  }
  const read = inputDecoder(event => {
    if (event.type === 'quit') return stop()
    if (event.type === 'supported' && event.id === id) return ready.resolve(true)
    if (event.type === 'pixels') {
      const next = (event.w / stdout.columns) / (event.h / stdout.rows)
      if (next >= .3 && next <= 1 && Math.abs(next - aspect) > .005) {
        aspect = next
        if (viewer) schedule({type:'resize'})
      }
      return
    }
    if (!active && event.key === 'q') return stop()
    if (!viewer || stopped) return
    if (event.type === 'release') { active = false; footer(); return }
    if (event.type === 'mouse') {
      const point = hit(box, event.col, event.row)
      if (!point) { active = false; footer(); return }
      if (event.code === 0) {
        active = true
        footer()
        schedule({type:'click',...point})
      } else schedule({type:'scroll', ...point, delta:event.code === 64 ? -90 : 90})
    } else if (!active && event.key === 'Enter') {
      active = true
      footer()
    } else if (active) schedule(event)
  })
  const end = () => stop()
  for (const sig of ['SIGINT','SIGTERM','SIGHUP']) process.on(sig,end)
  stdin.setRawMode(true)
  stdin.setEncoding('utf8')
  stdin.on('data',read)
  stdin.on('end',end)
  stdout.on('resize',resize)
  try {
    stdout.write(enter + probe(id))
    expired = setTimeout(() => ready.resolve(false), 1300)
    const graphics = await ready.promise
    if (stopped) return
    if (!graphics) throw Error('The terminal did not confirm Kitty graphics support. Open the HTML in a browser or try Ghostty outside a multiplexer.')
    chrome()
    stdout.write(line(6,'  Opening the prototype…',245))
    viewer = await viewHTML(html,box.viewport)
    if (stopped) return
    schedule({type:'resize'})
    poll = setInterval(() => { if (active) schedule() }, 400)
    const failure = await done.promise
    if (failure) throw failure
  } finally {
    stopped = true
    clearInterval(poll)
    clearTimeout(expired)
    clearImmediate(scheduled)
    stdin.off('data',read)
    stdin.setRawMode(false)
    stdin.pause()
    stdout.off('resize',resize)
    stdout.write((lastFrame ? remove(id) : '') + leave)
    if (viewer) await viewer.close()
    for (const sig of ['SIGINT','SIGTERM','SIGHUP']) process.off(sig,end)
  }
}
main().catch(error => {
  console.error(String(error.message).split('\n')[0].replace(/[\u0000-\u001f\u007f-\u009f]/g,''))
  process.exitCode=1
})
