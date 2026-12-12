def host_config(origin, instance_id):
    instance = {"schemaVersion":1,"origin":origin,"instanceId":instance_id,"credentialSlot":"none"}
    return {
        "bindingId":"speech-managed","bindingRevision":1,"configurationRef":"speech-managed","configuration":instance,
        "trust":{"publishers":[],"revokedPlugins":[],"revokedVersions":[],"revokedKeys":[],"denylistedHosts":[],"isFresh":False,"supportedFeatures":[]},
        "network":{"origins":[origin],"allowPrivate":True,"allowEmbeddedAuthorization":False,"deniedHosts":[],"deniedNetworks":[]},
        "credentials":[],"mediaTtlMs":600000,"transport":{"handshakeTimeoutMs":5000,"writeTimeoutMs":5000,"shutdownTimeoutMs":5000,"cancelGraceMs":100},
        "probe":None,
    }
