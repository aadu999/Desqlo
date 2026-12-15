# Host the Desqlo landing page

Publish only the [site directory](../site) at the root of the public domain. It contains static HTML, CSS, JavaScript, sample product screenshots, an installer and the [portable setup skill](../site/desqlo-install/SKILL.md). The interactive map uses example assignments. The page makes no gateway requests and needs no API keys or build step.

Preview from the repository root with `python3 -m http.server 8088 --bind 127.0.0.1 --directory site` and open [the local site](http://127.0.0.1:8088).

For Cloudflare Pages, select main, leave the build command empty, set the output directory to `site` and enable HTTPS. Keep the private gateway on a separate origin. Serve install.sh as plain text and SKILL.md as Markdown. Preserve the security headers in site/_headers.

## Release checklist

1. Update the release links, installer pins and setup options together. The public command and both agent methods use https://desqlo.pages.dev/install.sh.
2. Compute `shasum -a 256 site/install.sh`. Update the expected installer digest in site/site.js and site/desqlo-install/SKILL.md. Copy the exact Markdown into the skill preview in site/index.html. This duplication allows copying without permitting network requests under the site's content security policy.
3. Run `node --test tests/web/landing.test.mjs`. Check the sample nodes, all tour views and the terminal, prompt and skill copy buttons on desktop and mobile. Test blocked clipboard access too.
4. After deployment compare the live installer and skill to their repository files. A new domain needs matching HTTPS links and the same file checks before advertising it.
