import assert from 'node:assert/strict'

// Exercise the packaged document's CSP with browser image requests. Routing
// supplies only these disposable fixtures; no provider receives network traffic.
export async function smokeArtwork(page) {
  const prefix = `/__moviepilot_native_artwork_${Date.now()}__`
  const trusted = [
    'image.tmdb.org',
    'lain.bgm.tv',
    's4.anilist.co',
    'img.anili.st',
    'img9.doubanio.com',
    'artworks.thetvdb.com',
    'thetvdb.com',
    'www.thetvdb.com',
    'archive.org',
  ]
  const redirect = `https://coverartarchive.org${prefix}/redirect.png`
  const archive = `https://ia801234.us.archive.org${prefix}/cover.png`
  const denied = `https://untrusted-artwork.invalid${prefix}/denied.png`
  const urls = [...trusted.map((host) => `https://${host}${prefix}/cover.png`), redirect]
  const png = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/l9sAAAAASUVORK5CYII=',
    'base64',
  )
  const received = []
  const redirectFailures = []
  const matches = (url) => url.pathname.startsWith(prefix)
  const route = async (request) => {
    const url = request.request().url()
    received.push(url)
    if (url === redirect) {
      await request.fulfill({ status: 302, headers: { location: archive, 'cache-control': 'no-store' } })
    } else {
      await request.fulfill({
        status: 200,
        contentType: 'image/png',
        headers: { 'cache-control': 'no-store' },
        body: png,
      })
    }
  }
  // Playwright routes only the first request of a redirect chain. Intercept
  // this exact redirect destination through CDP so the test stays offline.
  const cdp = await page.context().newCDPSession(page)
  cdp.on('Fetch.requestPaused', async ({ requestId, request }) => {
    try {
      received.push(request.url)
      await cdp.send('Fetch.fulfillRequest', {
        requestId,
        responseCode: 200,
        responseHeaders: [{ name: 'Content-Type', value: 'image/png' }],
        body: png.toString('base64'),
      })
    } catch (error) {
      redirectFailures.push(error)
    }
  })
  try {
    await cdp.send('Fetch.enable', { patterns: [{ urlPattern: archive, requestStage: 'Request' }] })
    await page.context().route(matches, route)
    const results = await page.evaluate(
      async ({ urls, denied }) => {
        const violations = []
        const onViolation = (event) => {
          if (event.effectiveDirective === 'img-src') violations.push(event.blockedURI)
        }
        document.addEventListener('securitypolicyviolation', onViolation)
        const load = (url) =>
          new Promise((resolve) => {
            const image = new Image()
            const timeout = setTimeout(() => finish(false), 5000)
            const finish = (loaded) => {
              clearTimeout(timeout)
              image.onload = null
              image.onerror = null
              resolve({ url, loaded, width: image.naturalWidth, height: image.naturalHeight })
            }
            image.onload = () => finish(true)
            image.onerror = () => finish(false)
            image.src = url
          })
        try {
          const allowed = await Promise.all(urls.map(load))
          const blocked = await load(denied)
          // CSP violation events and the image error use separate event tasks.
          await new Promise((resolve) => setTimeout(resolve, 50))
          return { allowed, blocked, violations }
        } finally {
          document.removeEventListener('securitypolicyviolation', onViolation)
        }
      },
      { urls, denied },
    )
    assert.deepEqual(redirectFailures, [])
    for (const result of results.allowed) {
      assert.equal(result.loaded, true, `Packaged CSP blocked trusted artwork: ${result.url}`)
      assert.equal(result.width, 1, `Trusted artwork did not decode: ${result.url}`)
      assert.equal(result.height, 1)
      assert(received.includes(result.url), `Artwork fixture was not intercepted: ${result.url}`)
    }
    assert(received.includes(archive), 'Cover Art Archive redirect did not reach the archive.org image fixture')
    assert.equal(results.blocked.loaded, false, 'Packaged CSP allowed an untrusted artwork host')
    assert(!received.includes(denied), 'The disallowed artwork request bypassed CSP')
    assert(
      results.violations.some((uri) => uri === denied || uri === new URL(denied).origin),
      'The control image did not produce an img-src CSP violation',
    )
    console.log(
      'PASS: packaged artwork CSP accepts metadata/music providers and archive.org redirects; untrusted hosts stay blocked.',
    )
  } finally {
    try {
      await page.context().unroute(matches, route)
    } finally {
      try {
        await cdp.send('Fetch.disable')
      } finally {
        await cdp.detach()
      }
    }
  }
}
