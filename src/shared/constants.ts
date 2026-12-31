export const METHODS = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'] as const

/** The functions the page may call in the main process. The preload exposes these and nothing else. */
export const CHANNELS = [
  'boot',
  'refresh',
  'openWorkspace',
  'pickWorkspace',
  'forgetWorkspace',
  'readRequest',
  'writeRequest',
  'createRequest',
  'relocateRequest',
  'removeItem',
  'createFolder',
  'renameFolder',
  'readFolder',
  'writeFolder',
  'writeEnvironments',
  'updateSettings',
  'send',
  'cancel',
  'copyCurl',
  'copyText',
  'saveBody',
  'history',
  'historyEntry',
  'clearHistory',
  'planOpenApi',
  'applyImport',
  'pickFile',
  'flushed'
] as const
