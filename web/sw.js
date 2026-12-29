/* Meshcall PWA service worker.
 *
 * - push: показывает Notification с заголовком/текстом из зашифрованного пуша.
 * - notificationclick: фокусирует открытое окно или открывает нужное маршрута
 *   (path-based go_router, без hash).
 */

self.addEventListener('install', () => self.skipWaiting());
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()));

self.addEventListener('push', (event) => {
  let title = 'Meshcall';
  let body = '';
  let data = {};
  try {
    const payload = event.data.json();
    title = payload.title || title;
    body = payload.body || '';
    data = payload.data || {};
  } catch (e) {
    // Не-JSON пуш — показываем как есть.
    if (event.data) body = event.data.text();
  }
  event.waitUntil(
    self.registration.showNotification(title, {
      body: body,
      data: data,
      tag: data.call || data.chat || data.channel || 'meshcall',
      icon: 'icons/Icon-192.png',
      badge: 'icons/Icon-192.png',
    })
  );
});

self.addEventListener('notificationclick', (event) => {
  event.notification.close();
  const data = event.notification.data || {};
  let path = '/';
  if (data.type === 'incoming_call' && data.chat) {
    path = '/call/' + data.chat;
  } else if (data.type === 'new_message' && data.chat) {
    path = '/chat/' + data.chat;
  } else if (data.type === 'voice_channel' && data.channel) {
    path = '/voice/' + data.channel;
  }
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((clients) => {
      // Фокусируем уже открытое окно, если оно есть.
      for (const client of clients) {
        if ('focus' in client) return client.focus();
      }
      // Иначе открываем новое окно на нужном маршруте.
      if (self.clients.openWindow) return self.clients.openWindow(path);
    })
  );
});

// Тапы из уже открытого окна (iOS иногда шлёт сюда) — пробрасываем в приложение.
self.addEventListener('message', (event) => {
  if (event.data && event.data.type === 'meshcall-notification-tap') {
    self.clients.matchAll({ type: 'window' }).then((clients) => {
      for (const client of clients) client.postMessage(event.data);
    });
  }
});