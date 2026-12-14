# Host the Desqlo landing page

Publish only the [site directory](../site) at the root of the public domain. It contains static HTML, CSS, JavaScript, the logo and a shell script. The interactive preview uses sample data. It needs no API, environment variables, build step or secrets.

For local preview run `python3 -m http.server 8088 --bind 127.0.0.1 --directory site` and visit [the local site](http://127.0.0.1:8088).

For a static host such as Cloudflare Pages, select the repository and main branch, leave the build command empty and set the output directory to `site`. Add the chosen custom domain and enable HTTPS. Serve install.sh as plain text. Keep the private gateway on a separate origin. Never publish the repository root or route the marketing website to the agent.

Verify the site on desktop and mobile, try the sample device buttons and compare the copied command with the [install guide](guided-install.md). The command points to GitHub so domain changes do not affect installation. Before advertising a branded install URL, compare the hosted script with the reviewed revision and ensure no HTML error page or redirect is served in its place.
