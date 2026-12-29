import { closeObject, prepareObject } from './finish.js'
import { fillGaps } from './fill.js'
import { answer } from './workerClient.js'

answer({ prepareObject, closeObject, fillGaps })
