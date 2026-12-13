package cn.treedeep.demo;

public interface OrderRepository {
    Order find(String id);
    void save(Order order);
}
