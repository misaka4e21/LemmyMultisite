#!/usr/bin/env bash
set -Eeuo pipefail

base_url="${MULTISITE_API_URL:-http://127.0.0.1:8640}"
install_user="${MULTISITE_INSTALLATION_ADMIN_USERNAME:-lemmy_install}"
install_password="${MULTISITE_INSTALLATION_ADMIN_PASSWORD:-lemmy-install-password}"
site_password="${MULTISITE_SITE_ADMIN_PASSWORD:-lemmy-site-password}"

login=$(curl --fail --silent --show-error \
  -H 'Content-Type: application/json' \
  -H 'Host: lemmy-alpha' \
  -d "{\"username\":\"$install_user\",\"password\":\"$install_password\"}" \
  "$base_url/api/v4/installation/login")
token=$(printf '%s' "$login" | python3 -c 'import json,sys; print(json.load(sys.stdin)["jwt"])')

existing=$(curl --fail --silent --show-error \
  -H "Authorization: Bearer $token" \
  -H 'Host: lemmy-alpha' \
  "$base_url/api/v4/installation/sites")

for site in beta gamma delta epsilon; do
  if printf '%s' "$existing" | SITE="$site" python3 -c 'import json,sys; import os; host="lemmy-"+os.environ["SITE"]; sys.exit(0 if any(s["local_site"]["hostname"] == host for s in json.load(sys.stdin)) else 1)'; then
    printf '%s already exists\n' "lemmy-$site"
    continue
  fi

  curl --fail --silent --show-error \
    -H "Authorization: Bearer $token" \
    -H 'Content-Type: application/json' \
    -H 'Host: lemmy-alpha' \
    -d "{\"hostname\":\"lemmy-$site\",\"site_name\":\"lemmy-$site\",\"admin_username\":\"lemmy_$site\",\"admin_password\":\"$site_password\"}" \
    "$base_url/api/v4/installation/sites" >/dev/null
  printf '%s created\n' "lemmy-$site"
done
