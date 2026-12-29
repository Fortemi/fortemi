"""Exercise the offline package example against Fortemi's existing hosted chart."""

import copy
from datetime import datetime, timedelta
import json
from pathlib import Path
import re
import subprocess

import yaml

HERE = Path(__file__).resolve().parent
CHART = HERE.parents[1] / "deploy/helm/fortemi"
WORKLOADS = {"api": "core", "worker": "core", "migrate": "core", "mcp": "mcp"}
REPOS = {"core": "core-hosted", "mcp": "mcp", "hotm": "hotm-ui", "webAuth": "web-auth"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def fields(obj, names):
    require(set(obj) == set(names.split()), f"expected only {names}")


def validate(plan):
    fields(plan, "format fixtureOnly chart images workloads platforms coreValues "
                 "bffValues entitlement privateDelivery qualification")
    fields(plan["chart"], "name version archiveDigest")
    fields(plan["qualification"], "profile packetDigest evidenceIndexDigest checkAt "
                                  "refreshBefore validUntilCeiling")
    fields(plan["bffValues"], "origin configMapName trustConfigMapName runtimeSecretName "
                              "sessionBackend")
    core = plan["coreValues"]
    fields(core, "env extraEnv mcp")
    fields(core["env"], "ISSUER_URL FORTEMI_AUTH_AUDIENCE")
    fields(core["mcp"], "baseUrl")
    require(core["env"]["ISSUER_URL"] == "https://id.example.invalid/realms/example" and
            core["env"]["FORTEMI_AUTH_AUDIENCE"] == "fortemi-api", "unexpected identity")

    require(plan["fixtureOnly"] is True and plan["format"] == "fortemi-commercial-plan/v1",
            "expected planning fixture")
    require(plan["workloads"] == dict(WORKLOADS, stageAssets="hotm", bff="webAuth"),
            "unexpected workload mapping")
    require(plan["platforms"] == ["linux/amd64", "linux/arm64"], "missing platform")
    chart = plan["chart"]
    require(chart["name"] == "fortemi-suite" and
            re.fullmatch(r"0[.]1[.]0-preview[.][1-9][0-9]*", chart["version"]), "bad preview")
    require(plan["entitlement"] == {"provider": "license-manager", "dimension": "deployment",
                                    "quantity": 1}, "unexpected entitlement")
    private = plan["privateDelivery"]
    fields(private, "registry imagePullSecrets entitlement")
    require(private["registry"] == "private.example.invalid" and
            private["imagePullSecrets"] == [{"name": "buyer-registry-reader"}] and
            private["entitlement"] == {"provider": "signed-grant", "existingSecret": "buyer-license"},
            "expected private registry and grant references")
    packet = plan["qualification"]
    require(packet["profile"] == "hotm", "wrong profile")
    now, refresh, ceiling = [
        datetime.strptime(packet[key], "%Y-%m-%dT%H:%M:%SZ")
        for key in ("checkAt", "refreshBefore", "validUntilCeiling")
    ]
    require(now < refresh <= ceiling - timedelta(hours=72), "refresh packet")
    pins = [chart["archiveDigest"], packet["packetDigest"], packet["evidenceIndexDigest"]]
    require(plan["images"].keys() == REPOS.keys(), "wrong image set")
    for name, image in plan["images"].items():
        fields(image, "registry repository tag digest")
        require(image["registry"] == "regional.example.invalid" and
                image["repository"] == "seller/" + REPOS[name] and
                image["tag"] == chart["version"], "wrong image source or tag")
        pins.append(image["digest"])
    require(len(set(pins)) == len(pins) and
            all(re.fullmatch("sha256:[0-9a-f]{64}", pin) for pin in pins), "bad digest")
    bff = plan["bffValues"]
    require(bff["sessionBackend"] == "postgres" and
            bff["origin"] == "https://memory.example.invalid" and
            bff["origin"] + "/mcp" == plan["coreValues"]["mcp"]["baseUrl"], "BFF mismatch")
    for field in ("configMapName", "trustConfigMapName", "runtimeSecretName"):
        require(re.fullmatch("web-auth-[a-z-]+", bff[field]), "expected object name")
    require(plan["coreValues"]["extraEnv"] == [{
        "name": "FORTEMI_AWS_KMS_KEY_ID",
        "valueFrom": {"secretKeyRef": {"name": "fortemi-kms", "key": "FORTEMI_AWS_KMS_KEY_ID"}}
    }], "expected KMS secret reference")


def render(plan, private=None):
    values = copy.deepcopy(plan["coreValues"])
    pulls = private["imagePullSecrets"] if private else []
    values["imagePullSecrets"] = pulls
    expected = {}
    for name, target in (("core", values), ("mcp", values["mcp"])):
        image = plan["images"][name]
        registry = private["registry"] if private else image["registry"]
        repo = registry + "/" + image["repository"]
        target["image"] = {"repository": repo, "digest": image["digest"]}
        expected[name] = repo + "@" + image["digest"]
    args = [str(CHART), "-f", str(CHART / "values-hosted-single-tenant.yaml"), "-f", "-"]
    stdin = json.dumps(values)
    subprocess.run(["helm", "lint", "--strict", *args], input=stdin, text=True, check=True)
    output = subprocess.check_output(["helm", "template", "suite", *args], input=stdin, text=True)
    seen = set()
    for obj in yaml.safe_load_all(output):
        if not obj:
            continue
        require(obj["kind"] != "Secret", "unexpected Secret")
        if obj["kind"] not in ("Deployment", "Job"):
            continue
        role = obj["metadata"]["labels"]["app.kubernetes.io/component"]
        pod = obj["spec"]["template"]["spec"]
        require(pod.get("imagePullSecrets", []) == pulls, f"unexpected pull identity on {role}")
        images = [c["image"] for c in pod.get("initContainers", []) + pod["containers"]]
        require(role not in seen and images == [expected[WORKLOADS[role]]], "unexpected pod")
        seen.add(role)
    require(seen == WORKLOADS.keys(), "missing hosted workload")


def negative_controls(plan):
    cases = [
        ("bffValues.password", "inline"),
        ("coreValues.env.REQUIRE_AUTH", "false"),
        ("images.core.tag", "latest"),
        ("images.webAuth.digest", "sha256:1234"),
        ("images.hotm.registry", "other.example.invalid"),
        ("workloads.bff", "hotm"),
        ("qualification.checkAt", plan["qualification"]["refreshBefore"]),
        ("qualification.validUntilCeiling", "2000-01-07T23:59:59Z"),
        ("coreValues.extraEnv", [{"name": "EXAMPLE", "value": "inline"}]),
    ]
    for path, bad in cases:
        candidate = copy.deepcopy(plan)
        obj = candidate
        *parts, key = path.split(".")
        for part in parts:
            obj = obj[part]
        obj[key] = bad
        try:
            validate(candidate)
        except ValueError:
            continue
        raise ValueError(f"accepted invalid {path}")
    print(f"{len(cases)} negative controls rejected")


if __name__ == "__main__":
    fixture = json.loads((HERE / "package.example.json").read_text())
    validate(fixture)
    negative_controls(fixture)
    render(fixture)
    render(fixture, fixture["privateDelivery"])
    print("PASS: four hosted Core workloads with regional and private digest overlays")
