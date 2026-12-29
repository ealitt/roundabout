// Downloads that survive a bad line. A model is one large file, and one hiccup would lose all
// of it, so it comes in pieces, and a piece that breaks off is asked for again.
const PIECE = 16 * 1024 * 1024
const TRIES = 5
const pause = (ms) => new Promise((r) => setTimeout(r, ms))

async function stubborn(work) {
  for (let n = 1; ; n++) {
    try {
      return await work()
    } catch (err) {
      if (n >= TRIES || err?.final) throw err
      await pause(400 * 2 ** n)
    }
  }
}

/**
 * fetch() for one large file. → a Response with the whole of it. `onFraction(0..1)`
 * A host that ignores the request for a piece just sends everything at once.
 */
export async function steadyFetch(url, { onFraction, get = fetch } = {}) {
  const pieces = []
  let got = 0
  let total = 0
  let type = ''
  for (;;) {
    const from = got
    const answer = await stubborn(async () => {
      const r = await get(url, { headers: { Range: `bytes=${from}-${from + PIECE - 1}` } })
      // Asked for more than there is: the last piece ended exactly at the end.
      if (r.status === 416 && from > 0) return { done: true }
      if (!r.ok) throw Object.assign(new Error(`${r.status} for ${String(url).split('?')[0]}`), { final: r.status >= 400 && r.status < 500 && r.status !== 429 })
      const body = await r.arrayBuffer()
      return { body, whole: r.status !== 206, type: r.headers.get('content-type') ?? '', size: Number(r.headers.get('content-range')?.split('/')[1]) || 0 }
    })
    if (answer.done) break
    // A piece can't be joined to a whole file.
    if (answer.whole) return new Response(answer.body, { headers: headers(answer.type, answer.body.byteLength) })
    pieces.push(answer.body)
    got += answer.body.byteLength
    total ||= answer.size
    type ||= answer.type
    if (total) onFraction?.(Math.min(1, got / total))
    if (total ? got >= total : answer.body.byteLength < PIECE) break
  }
  return new Response(new Blob(pieces), { headers: headers(type, got) })
}
const headers = (type, size) => ({ 'content-type': type || 'application/octet-stream', 'content-length': String(size) })
