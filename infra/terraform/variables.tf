variable "environment" {
  type = string
  validation {
    condition     = contains(["staging", "prod"], var.environment)
    error_message = "environment must be staging or prod."
  }
}

variable "region" {
  type = string
}

variable "domain_name" {
  description = "Public hostname for the ALB (ACM cert). Point a CNAME/alias at alb_dns_name."
  type        = string
}

variable "instance_type" {
  type    = string
  default = "t4g.small"
}

variable "db_instance_class" {
  type    = string
  default = "db.t4g.micro"
}

variable "waf_rate_limit" {
  description = "Max requests per client IP per 5 minutes before WAF blocks."
  type        = number
  default     = 2000
}
