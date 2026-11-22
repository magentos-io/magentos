# OpenBao for the local stack (docs/SECRETS.md): one node, Raft storage on the
# openbao-data volume, unsealed at start with the static key the compose file
# hands it in MAGENTOS_OPENBAO_SEAL_KEY. Plain HTTP on the compose network
# only: do not publish it as is.
disable_mlock = true
ui            = false

storage "raft" {
  path    = "/openbao/file"
  node_id = "magentos-local"
}

listener "tcp" {
  address     = "0.0.0.0:8200"
  tls_disable = true
}

api_addr     = "http://openbao:8200"
cluster_addr = "http://openbao:8201"

seal "static" {
  current_key_id = "local-1"
  current_key    = "env://MAGENTOS_OPENBAO_SEAL_KEY"
}
