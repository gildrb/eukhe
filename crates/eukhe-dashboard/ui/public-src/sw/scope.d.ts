
interface WorkerGlobalScope {
  readonly clients: ServiceWorkerGlobalScope["clients"];
  readonly registration: ServiceWorkerGlobalScope["registration"];
  skipWaiting: ServiceWorkerGlobalScope["skipWaiting"];
}

interface WorkerGlobalScopeEventMap {
  install: ExtendableEvent;
  activate: ExtendableEvent;
}
