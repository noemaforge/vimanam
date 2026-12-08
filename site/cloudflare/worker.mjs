const docsHost = 'docs.vimanam.dev';
const homeAssetPrefix = '/home-assets/';

export default {
  fetch(request, env) {
    const url = new URL(request.url);
    const { pathname } = url;

    if (pathname === '/_home' || pathname.startsWith('/_home/')) {
      return new Response('Not found', { status: 404 });
    }
    if (url.hostname === docsHost) {
      return env.ASSETS.fetch(request);
    }
    if (pathname === '/' || pathname.startsWith(homeAssetPrefix)) {
      url.pathname = pathname === '/' ? '/_home/' : '/_home/' + pathname.slice(homeAssetPrefix.length);
      return env.ASSETS.fetch(new Request(url, request));
    }
    if (pathname === '/favicon.svg' || pathname.startsWith('/.well-known/')) {
      return env.ASSETS.fetch(request);
    }

    url.protocol = 'https:';
    url.hostname = docsHost;
    url.port = '';
    if (pathname === '/docs' || pathname === '/docs/') url.pathname = '/';
    return Response.redirect(url, 308);
  },
};
