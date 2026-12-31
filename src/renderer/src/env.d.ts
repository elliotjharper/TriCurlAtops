import type { TernApi } from '../../shared/api'

declare global {
  interface Window {
    tern: TernApi
    onFlush(listener: () => void): void
  }
}
