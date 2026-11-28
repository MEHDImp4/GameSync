const element = (id) => document.getElementById(id);
let busy = false;

function message(text = "") {
  element("status").textContent = text;
}

async function request(path, method = "GET", body) {
  const response = await fetch("/admin/api/" + path, {
    method,
    headers: { "X-GameSync-Admin": "1", "Content-Type": "application/json" },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) throw new Error("Le serveur a refusé l’opération (" + response.status + ").");
  return response.status === 204 ? undefined : response.json();
}

async function run(action) {
  if (busy) return;
  busy = true;
  message();
  try {
    await action();
  } catch (error) {
    message(error.message);
  } finally {
    busy = false;
  }
}

async function refresh() {
  const devices = await request("devices");
  element("empty").hidden = devices.length > 0;
  element("devices").replaceChildren(...devices.map((device) => {
    const row = document.createElement("li");
    const info = document.createElement("div");
    const name = document.createElement("strong");
    name.textContent = device.name;
    const details = document.createElement("small");
    const role = device.administrator ? "Administrateur" : "Standard";
    const seen = device.last_seen ? new Date(device.last_seen * 1000).toLocaleString() : "Activité inconnue";
    details.textContent = [role, device.revoked ? "Révoqué" : "Actif", seen].join(" · ");
    info.append(name, details);
    row.append(info);
    if (!device.revoked) {
      const revoke = document.createElement("button");
      revoke.className = "secondary";
      revoke.textContent = "Révoquer";
      revoke.addEventListener("click", () => run(async () => {
        if (!confirm("Révoquer « " + device.name + " » ? Il devra être appairé à nouveau.")) return;
        await request("devices/" + encodeURIComponent(device.id), "DELETE");
        await refresh();
        message("Appareil révoqué.");
      }));
      row.append(revoke);
    }
    return row;
  }));
}

element("refresh").addEventListener("click", () => run(refresh));
element("generate").addEventListener("click", () => run(async () => {
  const administrator = element("role").value === "admin";
  const { code } = await request("invitations", "POST", { administrator });
  element("code").value = code;
  element("invitation").hidden = false;
  message(administrator ? "Code administrateur généré." : "Code standard généré.");
}));
element("copy").addEventListener("click", async () => {
  const input = element("code");
  input.select();
  try {
    await navigator.clipboard.writeText(input.value);
    message("Code copié.");
  } catch {
    message("Code sélectionné. Utilise Ctrl+C pour le copier.");
  }
});

void run(refresh);
