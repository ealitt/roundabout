// Calls the geometry worker. One job at a time is all the app needs.
import { workerClient } from './workerClient.js'

const client = workerClient(() => new Worker(new URL('./finish.worker.js', import.meta.url), { type: 'module' }), 'The geometry step')
export const geometry = client.ask
export const stopGeometry = client.stop
