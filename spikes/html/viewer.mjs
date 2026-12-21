import { chromium } from 'playwright-core'

// A fresh, disposable context. No user's browser profile or file:// URL.
export async function viewHTML(html, viewport) {
  const browser = await chromium.launch({
    ...(process.env.NAIVE_CHROME ? { executablePath: process.env.NAIVE_CHROME } : { channel: 'chrome' }),
    chromiumSandbox: true, headless: true,
    handleSIGINT: false, handleSIGTERM: false, handleSIGHUP: false,
  })
  try {
    const context = await browser.newContext({
      viewport, deviceScaleFactor: 1, offline: true, serviceWorkers: 'block', acceptDownloads: false
    })
    await context.route('**/*', route => route.abort())
    await context.routeWebSocket('**/*', socket => socket.close())
    const page = await context.newPage()
    page.setDefaultTimeout(5000)
    const host = 'https://naive.invalid/'
    await page.route(host, route => route.fulfill({
      contentType: 'text/html',
      body: '<!doctype html><style>body{margin:0;background:#12141b}iframe{display:block;border:0;width:100vw;height:100vh}</style><iframe sandbox="allow-scripts"></iframe>'
    }), { times: 1 })
    await page.goto(host)
    const policy = [
      "default-src 'none'", "script-src 'unsafe-inline'", "style-src 'unsafe-inline'",
      'img-src data: blob:', 'font-src data:', "base-uri 'none'", "form-action 'none'"
    ].join('; ')
    const source = '<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="' + policy + '">' + html
    await page.locator('iframe').evaluate((frame, source) => new Promise(resolve => {
      frame.onload = () => { frame.contentWindow.focus(); resolve() }
      frame.srcdoc = source
    }), source)
    return {
      resize: size => page.setViewportSize(size),
      capture: () => page.screenshot({ type: 'png', timeout: 5000 }),
      async handle(event) {
        switch (event.type) {
          case 'press': return page.keyboard.press(event.key)
          case 'text': return page.keyboard.insertText(event.text)
          case 'click': return page.mouse.click(event.x, event.y)
          case 'scroll':
            await page.mouse.move(event.x, event.y)
            return page.mouse.wheel(0, event.delta)
        }
      },
      close: () => browser.close()
    }
  } catch (error) {
    await browser.close()
    throw error
  }
}
