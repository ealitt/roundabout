// Growing the model one photo at a time: which photo next, where it was taken, which points
// it adds, and when the whole model is solved again.
//
// The schedule follows the published design notes of Spirula Studio's SfM module (which
// follow COLMAP): the best placed photo first and ranked again after each one, votes for
// what a feature is instead of the first answer, points from all photos that see them, a
// small solve after every photo and a full one as the model grows, and a way back for photos
// that turn out wrong. Written from those notes; no code of theirs (GPL) is in here. The
// solvers are WebSfM's.
import { distortionIdentifiable, focalIsMeasured, registrationRadialTerms, registrationTerms, withoutDistortionTerms } from '../../../engine/src/core/sfm/selfCalSchedule.js'
import { projectPoint } from '../../../engine/src/core/sfm/geometry.js'
import { hasKp, kpX, kpY } from '../../../engine/src/core/sfm/keypointSet.js'
import { asPairList } from '../../../engine/src/core/sfm/matchCodec.js'
import { placeFromPartners } from '../../../engine/src/core/sfm/relativePlacement.js'
import { pnpSamplesFor, solvePnp } from '../../../engine/src/core/sfm/reconstruction.js'
import { linkPhotos } from './links.js'
import { spreadScore } from './spread.js'
import { errorAt, pointFrom } from './points.js'

export const GROW = {
  minInliers: 15, // photos hold on to at least this many points
  minShare: 0.25, // of the points the pose could see
  tries: 3, // attempts per photo before it waits for a better model
  again: 1.1, // … or for this much more to go by
  window: 6, // photos the small solve moves
  localRounds: 2,
  grown: 1.5, // a full solve when photos or points have grown this much
  rounds: 3, // of a full solve and cleaning up
  settled: 0.002, // stop when a round changes less than this share of the observations
  held: 40, // points a photo placed by its neighbors alone has to add
  weakShare: 0.5, // a photo keeping under half the floor after a solve goes back in the pool
}

/** Same call as WebSfM's registerImages: the model in `cameras` and `tracks` grows in place. */
export async function growModel(ctx) {
  const { imgs, donePairs, corrPairs = donePairs, Kmap, cfg, cameras, tracks, ids, keypointsAt, registeredUuids, log, imageByUuid } = ctx
  const { filterMaxReprojPx: gate, filterMinTriAngleDeg: minAngle, reprjThreshold } = cfg
  const say = (text, level = 'debug') => log(text, level, 'Sparse')
  const spent = {}
  const timed = async (what, run) => {
    const t = performance.now()
    const r = await run()
    spent[what] = (spent[what] ?? 0) + performance.now() - t
    return r
  }
  const links = linkPhotos({ pairs: donePairs, weak: corrPairs.filter((p) => p.weak), ids, count: ids.count })
  const inModel = new Uint8Array(ids.count)
  for (const u of registeredUuids) inModel[ids.img(u)] = 1
  const byImg = new Map(imgs.map((im) => [ids.img(im.uuid), im]))
  const camOf = (i) => cameras.get(ids.uuid(i))
  const samples = pnpSamplesFor(GROW.minShare)
  const pnpGate = reprjThreshold * Math.max(1, Math.min(cfg.pnpGateScale ?? 1, 2))
  const fixed = ctx.fixedCameras ?? null

  // ── What a waiting photo sees of the model ────────────────────────────────

  /**
   * Its features with the point each one stands for. Photos that know the feature vote. A tie
   * between two points says nothing, so that feature waits.
   */
  let claims = new Int32Array(0) // point → place in the answer, or -2 when two features tie
  let claimed = new Int32Array(0) // the photo that wrote it
  let turn = 0
  const candidates = []
  const votes = []
  function seen(i) {
    const set = keypointsAt(i)
    const points = []
    const features = []
    const strength = []
    turn++
    links.forEachFeature(i, (kp, from, to) => {
      let n = 0
      for (let k = from; k < to; k++) {
        const other = links.photo[k]
        if (!inModel[other]) continue
        const p = tracks.pointAt(other, links.feature[k])
        if (p < 0) continue
        const w = links.weak[k] ? 0.5 : 1
        let c = 0
        while (c < n && candidates[c] !== p) c++
        if (c === n) {
          candidates[n] = p
          votes[n++] = w
        } else votes[c] += w
      }
      if (!n || !hasKp(set, kp)) return
      let best = 0
      let tie = false
      for (let c = 1; c < n; c++) {
        if (votes[c] > votes[best]) [best, tie] = [c, false]
        else if (votes[c] === votes[best]) tie = true
      }
      if (tie) return
      const p = candidates[best]
      if (p >= claims.length) {
        const more = (old) => {
          const next = new Int32Array(Math.max(4096, p * 2))
          next.set(old)
          return next
        }
        claims = more(claims)
        claimed = more(claimed)
      }
      // One point is seen once in a photo: the feature more photos vouch for has it.
      if (claimed[p] !== turn) {
        claimed[p] = turn
        claims[p] = points.length
        points.push(p)
        features.push(kp)
        strength.push(votes[best])
      } else {
        const at = claims[p]
        if (votes[best] > strength[at]) [features[at], strength[at]] = [kp, votes[best]]
        else if (votes[best] === strength[at] && features[at] >= 0) features[at] = -1
      }
    })
    let m = 0
    for (let k = 0; k < points.length; k++)
      if (features[k] >= 0) {
        points[m] = points[k]
        features[m++] = features[k]
      }
    points.length = features.length = m
    return { points, features }
  }

  const sizeOf = (im) => [im.meta?.width || im.width || 2 * Kmap.get(im.uuid).cx, im.meta?.height || im.height || 2 * Kmap.get(im.uuid).cy]

  // ── Points ────────────────────────────────────────────────────────────────

  /** The free features of a placed photo: joined to a point that fits, or a new point. */
  function addPoints(i) {
    const cam = camOf(i)
    const set = keypointsAt(i)
    let joined = 0
    let made = 0
    links.forEachFeature(i, (kp, from, to) => {
      if (tracks.pointAt(i, kp) >= 0 || !hasKp(set, kp)) return
      let near = -1
      let off = gate
      const views = [{ i, kp, cam, x: kpX(set, kp), y: kpY(set, kp) }]
      for (let k = from; k < to; k++) {
        const o = links.photo[k]
        if (!inModel[o] || links.weak[k]) continue
        const okp = links.feature[k]
        const p = tracks.pointAt(o, okp)
        if (p >= 0) {
          if (tracks.viewKp(p, i) >= 0) continue
          const e = errorAt(cam, tracks.x(p), tracks.y(p), tracks.z(p), views[0].x, views[0].y)
          if (e < off) [near, off] = [p, e]
          continue
        }
        const os = keypointsAt(o)
        if (hasKp(os, okp) && !views.some((v) => v.i === o)) views.push({ i: o, kp: okp, cam: camOf(o), x: kpX(os, okp), y: kpY(os, okp) })
      }
      if (near >= 0) {
        tracks.addView(near, i, kp)
        joined++
        return
      }
      if (views.length < 2) return
      const found = pointFrom(views, { gate, minAngle })
      if (!found) return
      const p = tracks.addPoint(...found.at)
      for (const v of found.views) tracks.addView(p, v.i, v.kp)
      made++
    })
    return { joined, made }
  }

  // ── Solving ───────────────────────────────────────────────────────────────

  // A focal from the photo's own data stays put while the model is small; a guessed one is
  // solved from the start. Bending of the lens joins once enough photos show it.
  const holdFocal = cfg.selfCalHoldMeasuredFocal !== false && [...Kmap.values()].every((K) => focalIsMeasured(K?.source))
  function lensTerms() {
    const all = cfg.refineIntrinsics
    if (all === 'none' || cameras.size < (cfg.distortionCalMinCams ?? 6)) return 'none'
    let many = 0
    let obs = 0
    tracks.forEachPoint((p) => {
      const n = tracks.viewCount(p)
      if (n >= 3) many++
      obs += n
    })
    const known = distortionIdentifiable({ nCams: cameras.size, nTracks: tracks.liveCount(), nMultiViewTracks: many })
    let terms = known.ok ? all : known.scope === 'all' ? 'none' : withoutDistortionTerms(all)
    if (cfg.selfCalStaged && terms !== 'none') terms = registrationRadialTerms(terms, { nCams: cameras.size, nObs: obs }, cfg.registrationLensTerms ?? 'k1')
    return registrationTerms(terms, { holdFocal })
  }

  const observations = () => {
    let n = 0
    tracks.forEachPoint((p) => (n += tracks.viewCount(p)))
    return n
  }

  /** Solve everything, clean up, complete the points, and again until it no longer changes. */
  async function settle(label, rounds = GROW.rounds) {
    for (let r = 0; r < rounds; r++) {
      const before = observations()
      await timed('solve', () => ctx.runBundleAdjust(`${label}${r ? `, round ${r + 1}` : ''} (${cameras.size} photos)`, cfg.interimBaIterations, lensTerms(), { preFilter: true, warm: r > 0 }))
      const f = ctx.filterTracks({ maxReprojPx: r ? gate : gate * 1.5, minTriAngleDeg: minAngle })
      const merged = ctx.mergeTracks(gate)
      ctx.refreshTracks()
      const joined = ctx.foldOneEndpointMatches(gate)
      let made = 0
      await timed('points', () => {
        for (const u of cameras.keys()) made += addPoints(ids.img(u)).made
      })
      const gone = dropWeak()
      const change = (f.obsRemoved + merged + joined + made * 2 + gone * GROW.minInliers) / Math.max(1, before)
      say(`Round ${r + 1}: ${f.obsRemoved} observations out, ${merged} points joined, ${joined} observations and ${made} points in (${(change * 100).toFixed(2)}%), ${gone} photos back in the pool`)
      if (change < GROW.settled) break
    }
    version++
    solvedAt = { photos: cameras.size, points: tracks.liveCount() }
  }

  /** Photos the solved model hardly holds. They may come back with a better pose. */
  function dropWeak() {
    if (cameras.size < 4) return 0
    const held = new Int32Array(ids.count)
    tracks.forEachPoint((p) => tracks.forEachView(p, (i) => held[i]++))
    let gone = 0
    for (const u of [...cameras.keys()]) {
      const i = ids.img(u)
      if (held[i] >= GROW.minInliers * GROW.weakShare || fixed?.has(u) || cameras.size < 4) continue
      takeOut(u)
      gone++
    }
    if (gone) ctx.refreshTracks()
    return gone
  }
  function takeOut(u) {
    const i = ids.img(u)
    const thin = []
    tracks.forEachPoint((p) => {
      if (tracks.viewKp(p, i) < 0) return
      tracks.removeView(p, i)
      if (tracks.viewCount(p) < 2) thin.push(p)
    })
    for (const p of thin) tracks.removePoint(p)
    cameras.delete(u)
    registeredUuids.delete(u)
    inModel[i] = 0
    say(`${imageByUuid(u)?.name ?? u} goes back in the pool`)
  }

  // ── Placing one photo ─────────────────────────────────────────────────────

  async function place(im, view, attempt) {
    const i = ids.img(im.uuid)
    const K = Kmap.get(im.uuid)
    const set = keypointsAt(i)
    const at3 = view.points.map((p) => ({ x: tracks.x(p), y: tracks.y(p), z: tracks.z(p) }))
    const at2 = view.features.map((kp) => ({ x: kpX(set, kp), y: kpY(set, kp) }))
    const pose = await solvePnp(at3, at2, K, { ransacThreshPx: pnpGate, maxIters: samples, seed: attempt })
    if (!pose) return 'no pose'
    const cam = { R: pose.R, t: pose.t, K }
    // Only points this pose could see speak for or against it.
    const [w, h] = sizeOf(im)
    let fair = 0
    const good = []
    at3.forEach((q, k) => {
      const s = projectPoint(cam, q.x, q.y, q.z)
      if (!s || s.u < 0 || s.v < 0 || s.u > w || s.v > h) return
      fair++
      if (Math.hypot(s.u - at2[k].x, s.v - at2[k].y) <= pnpGate) good.push(k)
    })
    if (good.length < GROW.minInliers || good.length < GROW.minShare * fair) return `${good.length} of ${fair} points fit`
    cameras.set(im.uuid, cam)
    registeredUuids.add(im.uuid)
    inModel[i] = 1
    for (const k of good) if (tracks.viewKp(view.points[k], i) < 0) tracks.addView(view.points[k], i, view.features[k])
    const added = addPoints(i)
    ctx.marginPhotos?.push({ uuid: im.uuid, name: im.name, correspondences: view.points.length })
    say(`Placed ${im.name}: ${good.length} of ${fair} points fit, ${added.joined} more joined, ${added.made} new`)
    return null
  }

  /**
   * At the end of a row a photo may share plenty with its neighbors and nothing with the
   * model, since only those neighbors saw it. Two of them, or one and a few known points,
   * still say where it was taken.
   */
  async function placeByNeighbors() {
    let placed = 0
    const byPhoto = new Map([...waiting.keys()].map((u) => [u, []]))
    for (const e of donePairs)
      for (const [u, o, isA] of [[e.idA, e.idB, true], [e.idB, e.idA, false]]) if (byPhoto.has(u) && cameras.has(o)) byPhoto.get(u).push([e, o, isA])
    const most = [...byPhoto].filter(([, l]) => l.length).sort((a, b) => b[1].length - a[1].length)
    for (const [u, pairs] of most) {
      const w = waiting.get(u)
      const i = ids.img(u)
      const set = keypointsAt(i)
      const partners = pairs.map(([e, o, isA]) => {
        const other = keypointsAt(ids.img(o))
        const list = asPairList(e.matches)
        const ptsNew = []
        const ptsReg = []
        for (let k = 0; k < list.length; k++) {
          const [mine, theirs] = isA ? [list.a(k), list.b(k)] : [list.b(k), list.a(k)]
          if (!hasKp(set, mine) || !hasKp(other, theirs)) continue
          ptsNew.push({ x: kpX(set, mine), y: kpY(set, mine) })
          ptsReg.push({ x: kpX(other, theirs), y: kpY(other, theirs) })
        }
        return { cam: cameras.get(o), ptsReg, ptsNew }
      })
      const known = seen(i)
      const key = `${partners.length}:${known.points.length}`
      if (w.byNeighbors === key) continue
      w.byNeighbors = key
      const anchors = known.points.map((p, k) => ({ X: [tracks.x(p), tracks.y(p), tracks.z(p)], x: kpX(set, known.features[k]), y: kpY(set, known.features[k]) }))
      const thresholdPx = (cfg.initEssentialThreshPx ?? 1.5) * (cfg.detectScaleFactor ?? 1)
      const r = await placeFromPartners(partners, Kmap.get(u), { thresholdPx, anchorGatePx: pnpGate }, anchors)
      if (!r.ok) {
        w.why = r.reason
        continue
      }
      cameras.set(u, { R: r.R, t: r.t, K: Kmap.get(u) })
      registeredUuids.add(u)
      inModel[i] = 1
      const { joined, made } = addPoints(i)
      if (joined + made < GROW.held) {
        takeOut(u)
        w.why = `its neighbors place it, but only ${joined + made} points agree`
        continue
      }
      say(`Placed ${w.im.name} by ${r.partners} neighbors: ${joined} points joined, ${made} new`)
      waiting.delete(u)
      ctx.marginPhotos?.push({ uuid: u, name: w.im.name, correspondences: 0, placedFromPairs: true })
      placed++
      await ctx.runLocalBundleAdjust?.(u, GROW.window, GROW.localRounds * 3)
      wake(u)
    }
    report()
    return placed
  }

  // ── The loop ──────────────────────────────────────────────────────────────

  let version = 0 // goes up when the whole model moved
  let solvedAt = { photos: 2, points: Math.max(1, tracks.liveCount()) }
  const waiting = new Map(imgs.filter((im) => !registeredUuids.has(im.uuid)).map((im) => [im.uuid, { im, score: 0, view: null, version: -1, fresh: true, tries: 0, triedAt: 0, why: '' }]))
  const total = imgs.length
  const report = () => ctx.reportPhase?.(Math.min(1, cameras.size / total), `Placed ${cameras.size} of ${total} photos`, { done: cameras.size, total })

  function look(w) {
    if (!w.fresh && w.version === version) return
    w.view = seen(ids.img(w.im.uuid))
    w.score = spreadScore(w.view.features, keypointsAt(ids.img(w.im.uuid)), sizeOf(w.im))
    w.fresh = false
    w.version = version
  }
  const mayTry = (w) => w.view.points.length >= GROW.minInliers && (w.tries < GROW.tries || w.score >= w.triedAt * GROW.again)

  /** Everything that could see the model anew after photo `u` joined it. */
  function wake(u) {
    const touched = new Set()
    for (const other of links.neighbors(ids.img(u))) {
      touched.add(other)
      if (inModel[other]) for (const far of links.neighbors(other)) touched.add(far)
    }
    for (const i of touched) {
      const w = waiting.get(ids.uuid(i))
      if (w) w.fresh = true
    }
  }

  async function sweep() {
    let placed = 0
    for (;;) {
      let best = null
      await timed('look', () => {
        for (const w of waiting.values()) {
          look(w)
          if (mayTry(w) && (!best || w.score > best.score)) best = w
        }
      })
      if (!best) return placed
      const { im } = best
      best.why = await timed('place', () => place(im, best.view, best.tries))
      if (best.why) {
        best.tries++
        best.triedAt = best.score
        say(`${im.name} waits: ${best.why}`)
        continue
      }
      waiting.delete(im.uuid)
      placed++
      report()
      await timed('local', () => ctx.runLocalBundleAdjust?.(im.uuid, GROW.window, GROW.localRounds * 3))
      wake(im.uuid)
      const grew = cameras.size >= solvedAt.photos * GROW.grown || tracks.liveCount() >= solvedAt.points * GROW.grown * 1.3
      // The first photos decide where all later ones go, so the small model is solved often.
      if (cameras.size <= 5 || grew) await grownSolve()
    }
  }
  async function grownSolve() {
    await timed('settle', () => settle('Solving the model', 1))
    rejoin()
  }
  /** Photos a solve threw out wait again. */
  function rejoin() {
    for (const im of imgs) if (!registeredUuids.has(im.uuid) && !waiting.has(im.uuid)) waiting.set(im.uuid, { im, score: 0, view: null, version: -1, fresh: true, tries: 0, triedAt: 0, why: '' })
  }

  report()
  let lastSize = -1
  for (let turn = 0; turn < 6; turn++) {
    const placed = await sweep()
    if (!waiting.size) break
    if (!placed && cameras.size === lastSize) break
    lastSize = cameras.size
    // Whoever still waits gets another look at a model that has settled.
    if (tracks.liveCount() >= 10 && cameras.size >= 3) await settle('Settling before another try')
    rejoin()
    for (const w of waiting.values()) Object.assign(w, { tries: 0, triedAt: 0 })
    if (await sweep()) continue
    if (waiting.size) await timed('neighbors', placeByNeighbors)
  }
  for (const w of waiting.values()) say(`${w.im.name} is not placed: ${w.why || `${w.view?.points.length ?? 0} points in view`}`, 'info')
  say(`Grown to ${cameras.size} of ${total} photos with ${tracks.liveCount()} points; ms: ${JSON.stringify(spent, (k, v) => (typeof v === 'number' ? Math.round(v) : v))}`, 'info')
  return { registered: cameras.size }
}
