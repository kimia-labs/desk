# App secrets, created empty. Values are put out of band (README), never via Terraform,
# so they never land in tfvars or state. JSON keys: SOLANA_RPC_URL, JUPITER_API_KEY,
# PACIFICA_API_KEY.

resource "aws_secretsmanager_secret" "app" {
  name = "desk-server/${var.environment}/app"
}
