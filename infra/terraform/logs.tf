# Container stdout (JSON logs) via Docker's awslogs driver.
resource "aws_cloudwatch_log_group" "app" {
  name              = "/desk-server/${var.environment}"
  retention_in_days = 30
}
