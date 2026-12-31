import { contextBridge, ipcRenderer } from 'electron'
import { CHANNELS } from '../shared/constants'

contextBridge.exposeInMainWorld(
  'tern',
  Object.fromEntries(CHANNELS.map((channel) => [channel, (...args: unknown[]) => ipcRenderer.invoke(`tern:${channel}`, ...args)]))
)
contextBridge.exposeInMainWorld('onFlush', (listener: () => void) => {
  ipcRenderer.on('tern:flush', () => listener())
})
