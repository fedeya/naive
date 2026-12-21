// Coordinates in the terminal start at 1. Chromium receives CSS pixels from 0.
export function layout(cols, rows, aspect = 0.5) {
  const top = 5
  const height = rows - top - 2
  const width = Math.min(cols - 4, Math.floor(height * 1.34 / aspect))
  if (width < 38 || height < 14) throw Error('Enlarge the terminal to see the demo.')
  const cssWidth = Math.max(360, Math.min(1280, Math.max(8 * width, 620 * width * aspect / height)))
  return {
    left: Math.floor((cols - width) / 2) + 1, top, width, height,
    viewport: { width: Math.round(cssWidth), height: Math.round(cssWidth * height / width / aspect) }
  }
}

export function hit(box, col, row) {
  const dx = col - box.left, dy = row - box.top
  if (dx < 0 || dy < 0 || dx >= box.width || dy >= box.height) return null
  return {
    x: Math.floor((dx + 0.5) * box.viewport.width / box.width),
    y: Math.floor((dy + 0.5) * box.viewport.height / box.height)
  }
}

export const at = (row, col = 1) => '\x1b[' + row + ';' + col + 'H'
const apc = params => '\x1b_G' + params + '\x1b\\'
export const probe = id => apc('a=q,i=' + id + ',t=d,f=24,s=1,v=1;AAAA') + '\x1b[14t'
export const remove = id => apc('a=d,d=I,i=' + id + ',q=2')

// Replace only our placement. In particular, never ask the terminal to clear all images.
export function picture(id, box, png) {
  const data = png.toString('base64')
  const params = 'a=T,f=100,t=d,i=' + id + ',p=1,C=1,c=' + box.width + ',r=' + box.height + ','
  let result = at(box.top, box.left)
  for (let i = 0; i < data.length; i += 4096) {
    const chunk = data.slice(i, i + 4096)
    const more = i + chunk.length < data.length ? 1 : 0
    result += apc((i === 0 ? params : '') + 'q=2,m=' + more + ';' + chunk)
  }
  return result
}

// Keep incomplete reports until the rest of the sequence arrives on stdin.
export function inputDecoder(emit) {
  let buffer = '', timer
  const special = { A:'ArrowUp', B:'ArrowDown', C:'ArrowRight', D:'ArrowLeft', H:'Home', F:'End', '3~':'Delete' }
  const keys = { '\r':'Enter', '\x7f':'Backspace', '\b':'Backspace', '\t':'Tab', '\x1b':'Escape' }
  return function read(data) {
    clearTimeout(timer)
    buffer += data
    while (buffer) {
      if (buffer.startsWith('\x1b_G')) {
        const end = buffer.indexOf('\x1b\\')
        if (end < 0) return
        const report = buffer.slice(3, end)
        buffer = buffer.slice(end + 2)
        const match = report.match(/^i=(\d+)(?:,[^;]*)?;OK$/)
        if (match) emit({type:'supported', id:Number(match[1])})
      } else if (buffer.startsWith('\x1b[')) {
        const seq = buffer.match(/^\x1b\[([0-?]*)([@-~])/)
        if (!seq) return
        buffer = buffer.slice(seq[0].length)
        const [, args, final] = seq
        if (args.startsWith('<') && final === 'M') {
          const [code, col, row] = args.slice(1).split(';').map(Number)
          if ([0, 64, 65].includes(code)) emit({type:'mouse', col, row, code})
        } else if (args.startsWith('4;') && final === 't') {
          const [,h,w] = args.split(';').map(Number)
          if (w > 0 && h > 0) emit({type:'pixels',w,h})
        } else if (special[args + final]) emit({type:'press',key:special[args + final]})
      } else if (buffer === '\x1b' || buffer === '\x1b_') {
        timer = setTimeout(() => { buffer = ''; emit({type:'press', key:'Escape'}) }, 55)
        return
      } else {
        const key = String.fromCodePoint(buffer.codePointAt(0))
        buffer = buffer.slice(key.length)
        if (key === '\x03' || key === '\x1d') emit({type:key === '\x03'?'quit':'release'})
        else if (keys[key]) emit({type:'press',key:keys[key]})
        else if (key >= ' ') emit(key.codePointAt(0)<127?{type:'press',key}:{type:'text',text:key})
      }
    }
  }
}
