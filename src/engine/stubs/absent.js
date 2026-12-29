// Stands in for packages WebSfM only needs for jobs this app doesn't do (learned
// features, survey databases, map projections). Keeps about 35 MB out of the download.
const absent = () => {
  throw new Error('This part of the engine is not included')
}
export default absent
export const env = { wasm: {} }
export const InferenceSession = { create: absent }
export const Tensor = absent
