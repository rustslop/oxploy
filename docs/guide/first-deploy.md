# First deploy

This walkthrough assumes the panel is installed and you are signed in as its
administrator ([install](install.md)).

## 1. A project and an environment

**Projects → New Project** asks for a name. A project holds environments
(`production` by default) and each environment holds applications, composes
and databases. Open the project; the environment page is the list you deploy
from.

## 2. An application

**Create Application** on the environment page. Give it a name and choose a
source:

- **Git repository** — the clone URL and branch. A public repository needs no
  credentials; a private one uses a Git provider or a deploy key (see
  **Git Providers** in Settings).
- **Docker image** — an image name and tag, for example `nginx:1.29`.
- **Upload** — a zip of the source tree.

Choose a builder. **Nixpacks** detects the language; **Dockerfile** uses the
one in the repository; **Railpack**, **Heroku** and **Paketo** are the other
buildpacks; **Static** publishes a directory. The build options on the
application page override the command, the Dockerfile path, the build context
and the publish directory.

Set the container port the application listens on (the default is 3000) and
any environment variables on the **Environment** tab. A variable can be
marked build-time, runtime or both; a secret is sealed with
`OXPLOY_DATA_KEY`.

## 3. Deploy

Press **Deploy**. The deployment is queued, then claimed by the job runner:

- the **Deployments** page and the application's **Deployments** tab show the
  queue and the history;
- the **Logs** tab streams the build and the container's output;
- a second deploy of the same application waits for the first, and a
  redeploy replaces the running container without dropping requests (the E2E
  scenario `app_redeploy_zero_downtime` proves it).

A failed build leaves the previous version serving. The deployment row says
`error` with the exit code and the last lines of the log; the application
page's **Rollback** keeps the images of earlier deploys.

## 4. Check it

The application answers on its container port inside the Swarm network. To
reach it from outside, add a domain ([domains](domains.md)); until then the
panel's **Terminal** tab and the service's `docker service logs` are the ways
to look inside.

The E2E scenarios that prove this path on a clean Docker host are
`app_image_deploy`, `app_git_dockerfile` and `app_redeploy_zero_downtime`;
the plan's [P05](../plans/05-applications.md) has the rest.